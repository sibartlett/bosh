# The web client

Status: **draft**. Expect changes. Built so far, in `web/`: signing in
(the card over plain `night`, the server's name, its errors and why a
session ended) and first-run setup's steps (the code, the owner's
account, Your server, Libraries, Playback and the end, with the step
list, Skip for now, Finish setup later and resuming); the foundations
from [DESIGN.md](../DESIGN.md#mapping-to-the-stack) (the tokens in
Tailwind 4, the theme script, the shared components in `web/src/ui/`);
the shell with its sidebar, top bar and bottom bar on phones, the user
menu with profile switching and Sign out, [Settings](#administration), Skip to content, `/` to search and the server bar; Home's rows from
`/api/v1/home` (a manual carousel of [recent arrivals](catalog.md#homes-carousel),
Continue Watching with a × and Undo for each work,
and each library's Recently Added), unknown row kinds skipped, and filling while
a library is scanned, with a library's first scan above the rows (the
files ready, the time left once known, See the scan in Settings for
administrators, and Dismiss once it's finished) and the works it finds
arriving with Bosh's ticket mark; a library as a sortable grid of posters, a page at a
time, with placeholders, the watched and unavailable badges and the
place, and Scan now for administrators of film libraries; a work's page
led by its backdrop with no poster ([Title logos](#title-logos)), its
title or logo and facts (year, runtime, age rating, genres) on the
hero's night, then the story, Released, "Directed by", Play or Resume split
with From the start, the place, the playback line opening How it plays
(copy, audio, subtitles, sent with the play request), and Cast & crew
(round portraits or initials, a person's jobs as one credit, searchable
past 24, each opening the person's page); More, for everyone, with Mark
as watched or unwatched (said under the actions with Undo; a film marked
watched part way through keeps its place, and Mark as unwatched says
"Back to Resume" with the time left), and for administrators also
Fix the match (the candidates with their scores and why, searching again,
or an id from TMDB or IMDb), Edit details (a draft of its fields, written together on Save,
with the value each replaced and a way back), Choose artwork (poster,
backdrop and logo, each picture with its language, a logo with its tone,
or the automatic choice; a logo also offers none, the title as text,
written together on Save) and
Scan its folder, and Copies and files folded at the foot (each copy's
files, and its seek previews: made, being made and how far, in line,
not made yet (in the backlog), couldn't be made with Try again and then what came of it, off for its
library with Change, waiting for its folder, or none for a `.strm` copy,
one in several files or one not in a folder on this server); a person's
page (photo or initials, what they're known for, born, a biography
clamped to three lines, and their works here with their part, narrowed
by job with counts in the address); and search as it's typed, titles,
people, box sets, collections and playlists, with the recent searches (kept in the browser for now) and
the libraries to browse. Search adds the first page of matching collections
from each accessible library and filters the current profile’s playlists by
name. A failed lookup can be retried without hiding the other results.
The event stream, for libraries changed, their
works changed (`works_changed`: found or lost by a scan, matched, by hand
too, their labels, details or artwork edited, their pictures fetched or refreshed in another language, or their
files probed, forgotten or removed, asked for again wherever they
show, once for an event however many libraries it names), the profile's own marks and place on a work (`work_changed`, from
another tab, a play or a Jellyfin app: its watched badge and place are
asked for again wherever they show, a place moving on at most every half
minute, with an immediate refresh when the player’s stop report succeeds),
and scans' starts and ends, told apart by each scan's number
(what this page itself removes, forgets or matches, it asks again for once
that's answered; a page asks again every few seconds while a
library it shows is scanned, a library its first page only, and stops at
the end, which refreshes Settings' folders; what the scan changed
refreshes every page showing titles once, a film's own too; the client opens the stream again itself from the
last event seen, waiting longer each time it's refused, and a hidden page
lets it go until it's shown, as HTTP/1.1 allows a server only a few
connections per browser; so does a page left for another address
(`pagehide`), which Chrome and Edge may keep for a minute to show again on
Back, and the fifth or sixth full load in that minute would wait about
50 s for a connection: shown again (`pageshow`), it opens the stream from
the last event seen, or asks again for what it shows if it had none, and
counts as down until it's open); a page that can't be brought up to date stays
as it was, under a notice with Retry. The player, loaded on demand, as
DESIGN.md draws it: over the whole window on night, its controls hiding
while it plays; the seek bar with its value said; quality, speed, audio and
subtitles, the subtitles' style and timing, and How it plays, from its
panels; the keys, listed with `?`; the system's media controls; Resume from
the place or Start over when it opens without being told where to start;
direct playback from the saved picture, including within a part;
cards for a work that can't play here, is unavailable, can't start, or
meets a limit; and the small player in a corner once it's left. Remote
control ([below](#casting-and-remote-control)): every signed-in page is a
player of the account on the remote socket, named from its browser and
system ("Chrome on Mac", sent as codes and worded on each page that shows
it, in that page's language), reporting what its player plays and obeying
play, pause, resume, seek, tracks, volume and stop. Browsers that can
seek and change speed also follow synchronized playback plans. Casting lets people
choose several compatible players, save groups and control each session and its queue. The casting and remote
control menu in the top bar lists this browser, the account's other
players and, for the household, its Cast and AirPlay devices (looked for
as the menu opens; what a device plays shown only to a profile that may
see it, else just "Playing") under "Play goes to" (another profile's are listed but
can't be chosen until switching profile), with Now playing (Pause or
Resume, and Stop) for the one chosen, whose name the trigger shows; and
Play, Resume and From the start on a work go there, saying so (an AirPlay
device that wants a PIN has it shown and typed beneath Play, then plays),
while Play here (in Play's ▾) stays in this browser. A work that
can't be reached says beneath Play that nothing has been removed, with Try
again, which says when it's the server that can't be reached, or what else went
wrong. Up Next at the credits, and next and previous, play from the
[queue](#the-player); the seek bar's preview pictures show from the play
answer's seek previews, or from `previews_ready` on the event stream once
they're made while it plays (from the one stream the pages share); chapters, the intro and credits ranges on the seek
bar, the preview's and value text's "Intro", "Credits" or chapter (its name, else "Chapter N" by its place), and Skip
intro show from the play answer's `markers` and `chapters`, and on a TV Skip intro and Up next take the
focus as they come, so the remote's OK presses them. Since phase 1b, also built: Who's watching?, PINs and a TV layout
driven by the remote or a game controller; Account, Settings → Users and Backups; shows, their
seasons and episode rows; Filters (watch status, genre, availability)
in film and show libraries; the playback
queue in the player and the cast menu; [Live TV](#live-tv)'s guide,
player, small player and recordings, and Settings → Live TV;
[Activity](#activity)'s Now playing, Tasks, Downloads, Dashboard and History;
the sidebar collapsing to its icons; and My List (its page, Home's shelf,
the sidebar's entry and a work's My List button) and the profile's
rating (the star among a work's actions and its five stars); long lists
drawn only near the window, and Back and Forward returning to where a
page was. The server [follows shows](automation.md#following) added to
My List. More on a show or its card has Follow and Stop following. Also built: a library's
Recommended, Collections (one grid, with sort and a search by name) and,
for films, Box sets; a collection's, box set's and playlist's pages;
Playlists; the rule builder; pinned rows on Home and a library's home;
moving in from Plex, in Settings; Settings → Logs; Background work and
quiet hours; and places beside addresses.

The client also supports [offline downloads](#offline-downloads) during and after conversion, [two-step sign-in,
passkeys and single sign-on](#signing-in), and [address checks](remote.md#the-check).
[Requests](#requests-and-the-calendar) includes Search everywhere, titles outside the
library, request rows and lists. The [notification bell](notifications.md#the-bell) links to history and
other people’s failed requests. [Email invitations](accounts.md#email-invitations) are built.
Request approvals and the calendar are planned.

Not yet: why a session ended, but for an administrator's Stop; a
Docker server with nothing mounted told apart (Libraries offers mount help
in Docker, but an empty folder list alone can't identify the cause), and the transcoder's address
in its error; collections and
playlists changed elsewhere (they show on the next refresh, but Home's
rows, which follow `home_changed`); "Starring"
and the best match's works under People in search; uploading artwork;
splitting copies, merging works and editions; the other library filters (year, resolution, dynamic range, from the browse
description), saved views;
Now playing for players
other than the one chosen, and its seek, tracks and volume; the bar
under a work's Play, with its icon and Stop, saying where it plays now (a plain
line says it for the device Play goes to); the player's Play on… and the
copy that plays here as it is, offered when the one asked for can't;
the works a finished first scan made ready, by kind (the scan's status
counts files, so Home says how many files are ready); Not matched on
search's results (they don't say a work's origin), and on a work waiting
beyond the newest 200 Needs a match lists; end-to-end tests.
The only first-party client in version 1 ([overview](overview.md#clients)).
Meets GEN-4 for the web client, and its side of API-2 (the generated
TypeScript library), AUTO-6 (the calendar) and NOTE-2 (the bell and web
push).
Starts from Pley's web app (`apps/web`), its stack and much of its code,
reworked for this server's API.

What the web client offers and the rules it follows: its screens, its
player, setup, account and administration. It says what each screen does
and why, not how it looks; the visual design is its own pass. The server
decides as much as it can (rows, filters, how a copy plays, what Automatic
does), so the web client mostly draws what it is told, and a feature the
server adds often needs no change here.

Contents: [Stack](#stack) · [Shape](#shape) ·
[The installed app](#the-installed-app) · [Signing in](#signing-in) ·
[First-run setup](#first-run-setup) · [Home](#home) ·
[Libraries](#libraries) · [A work's page](#a-works-page) ·
[A person's page](#a-persons-page) · [Search](#search) · [The player](#the-player) · [Music](#music) ·
[Live TV](#live-tv) · [Requests and the calendar](#requests-and-the-calendar) ·
[Casting and remote control](#casting-and-remote-control) ·
[Account](#account) · [Administration](#administration) ·
[Activity](#activity) · [When things go wrong](#when-things-go-wrong) ·
[Accessibility](#accessibility) · [Languages](#languages) ·
[Browsers and devices](#browsers-and-devices) · [Performance](#performance) ·
[Security](#security) · [Testing](#testing) · [Open questions](#open-questions)

## Stack

| Part                  | Choice                                                                                                                                     |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| Language, framework   | TypeScript, React, built with Vite                                                                                                         |
| Talking to the server | The TypeScript client library generated from the OpenAPI document ([api.md](api.md#the-openapi-document)), with TanStack Query for caching |
| Routes                | React Router; every screen has an address that can be bookmarked and shared within the household                                           |
| Styles                | Tailwind, with the design pass's tokens                                                                                                    |
| Words                 | i18next, in English until version 1, then more ([Languages](#languages))                                                                   |
| Video                 | The browser's own HLS where it plays it well (Safari), else hls.js on Media Source Extensions; direct play in `<video>`                    |
| Lists                 | Virtualized with TanStack Virtual: only the rows near the window are drawn, so a library of 50,000 works scrolls smoothly                  |
| QR codes              | uqr, drawn as SVG in the page: the authenticator app's address never leaves the browser                                                    |

- The built app is embedded in the server binary (GEN-3) and served at
  `/`; debug builds read it from disk so a change shows without
  rebuilding the server, as Pley's do.
- It uses only the public API, with nothing private to it, so anything
  the web client does an app could do.

## Shape

- **Navigation**: Home, My List, Downloads (where this device keeps them:
  [Offline downloads](#offline-downloads)), each library the profile sees, Live TV (where it may
  watch, after My List, once there's a lineup: a provider with a shown
  group; administrators too, who set it up from Settings → Live TV), Requests (after My List and Live TV, where it may request or has requests, from phase 7; Discover stood beside it from RQ6 until RQ9), and Search; the
  profile's picture opens the user menu: the current profile and its role; the account's other profiles, up to four, to switch to in
  one step (a lock on those that will ask for a PIN, which is typed in the
  menu, with a number pad); Account; and Sign out. A switch keeps the page where the new profile
  can see it, and goes Home where it can't; anything playing stops, its
  place saved for the profile that watched. With more than four, the row
  shows three and a fourth button, "More" with the count left over, which
  opens the "Who's watching?" picker; administrators
  also see Settings from the menu on phones. Settings sits at the bottom of the desktop sidebar
  and opens from the user menu on phones; for administrators Activity sits above it in both.
- **Library sidebar**: on wide screens, list every library visible to the active
  profile. Playlists is one entry alongside the media libraries. Opening
  it shows the profile’s individual playlists directly, with square cover art. On phones, Libraries opens
  the same list from the bottom bar and is highlighted on library and detail
  pages. Home, My List, Downloads and Live TV are direct destinations;
  Requests sits at the head of the Libraries sheet.
  On desk widths the sidebar collapses to its icons using the control by
  the logo or `[`. The choice stays in this browser
  ([DESIGN.md](../DESIGN.md#the-shell), "Collapsing the sidebar").
- **The top bar** holds search, the casting and remote control menu immediately to
  the left of the user menu (always at the top right), and the
  [notifications bell](notifications.md#the-bell) before casting. Pin **Needs attention**
  above Notifications for administrators with work outstanding. Each item
  links to its source. Include offline locations or connections, copies
  waiting for a match, file problems, a blocked move, settings awaiting
  confirmation, failed requests and, from phase 8, requests awaiting approval.
  Only the owner sees the prompt to trust a [reverse proxy](remote.md#named-proxies).
  Omit the section when empty.
- **Notifications**: on desktop the bell previews three tasks and five
  stories at most, with links to all tasks when truncated, **View all
  notifications** and Account → Notifications. Keep the footer reachable
  even in short windows. On phones and TV the bell opens the full
  [history](notifications.md#notification-history) directly. Keep it
  out of the sidebar. Show collapsible tasks above All and Unread,
  group stories by date and offer per-story read and unread actions.
  Both surfaces can mark the entire history read and open notification
  settings. See the [page design](../DESIGN.md#notifications-page).
  The [browser demo](../demo/README.md) gives each profile sample history
  with read and unread actions. It omits delivery settings and sends nothing
  outside the browser. Profiles follow Caminandes and Short Takes independently.
  Each has its own My List entry, Coming soon episode and alert. Short Takes
  plays across seasons. Movies has a sample box set, audience and critic
  scores and repeat watches. Alex can schedule a series and resolve
  overlapping recordings by skipping an airing or changing priority.
  Recorded plays sample videos. The owner can edit labels. The owner can also manage manual collections, arrange rows and
  libraries, edit details, choose artwork and match against the local sample
  catalog. Choose the match identifies the current candidate by provider and ID.
  Maya’s library and label limits apply alongside her age limit,
  including to shared collections and playback. Llama Drama offers chapters,
  Skip intro, English scene descriptions, stereo and mono audio, and a
  pre-encoded 480p alternative to 720p. Switching keeps the play position,
  and the profile’s subtitles and quality stay chosen for the next play.
  The browser simulates a movie request and collection on sample download
  devices. Maya can request once her limits allow it. Activity shows current downloads, plays and history. Each profile
  keeps its name and playback preferences and sees only notifications for
  titles it can access. Reset demo restores the sample household and library.
- **Live updates**: the web client holds the event stream
  ([api.md](api.md#events)) and refreshes what changed (a new episode, a
  watched mark from the TV, a connection's health) without reloading.
  One stream serves the shell's pages and the player alike, held above
  both, so moving between them doesn't drop it or miss what came
  meanwhile. It lets the stream go while the page is hidden or left for another
  address, and opens it again, caught up, as the page is shown.
- **The window's title**: each page names the window, or the browser's
  tab, after its heading, then Bosh: "Zoolander · Bosh", "Users · Settings
  · Bosh", "Results for “zoo” · Bosh". A season's address adds the season
  ("Slow Horses · Season 5 · Bosh"), and the player, while it covers the
  window, names what plays, offline too; small in a corner, it leaves the
  title to the page. While a page's name loads, its section's stands in
  ("Playlists · Bosh"), or "Bosh" alone, never the last page's or one half
  filled; leaving a page gives the title to the next. Sign-in, an
  invitation, "Who's watching?", a PIN and the end of setup name the
  server in place of Bosh ("Sign in · Den", "Ready · Den"); setup's steps
  name the step ("Your server · Setup · Bosh"), and its other screens
  their own heading ("Restore from a backup · Bosh"). Pages set it with
  `usePageTitle`, and sign-in and setup, which may send the person on
  before they draw, with `WindowTitle` (`web/src/ui/pageTitle.ts`).
- **Phone widths**: every screen works at 360 pixels wide; navigation
  becomes a bottom bar; the player goes full screen.
- **Installable**: a web app manifest and icons, so it can be added to a
  phone's home screen or a computer's dock. It opens with no server, on a
  page that says so ([The installed app](#the-installed-app)); browsing,
  search and streaming still need the server.
- **Kept out of search engines**: every answer, the Jellyfin-compatible
  API's too, says `X-Robots-Tag: noindex, nofollow`
  ([api.md](api.md#headers)), and the page says
  `<meta name="robots" content="noindex, nofollow">`, in case a proxy
  drops the header. The server answers `/robots.txt` itself
  (`crates/api/src/web.rs`, so a build without the client has it too),
  and lets crawlers in (an empty `Disallow:`): one kept out never reads
  the `noindex`, and may list an address linked from elsewhere, bare.
  Past sign-in, there is nothing for a crawler to reach.
- **No files saved to the device**: the web client never offers a file
  to keep. Its downloads are converted copies kept inside the app, in the
  browser's private storage, reached only through Bosh
  ([Offline downloads](#offline-downloads)); files as they are are for
  Jellyfin's apps ([playback.md](playback.md#downloads)).
- **Light and dark**: the web client follows the system's setting, or
  light or dark as the person picks it under Light or dark in Account → Appearance
  or at the foot of the sign-in pages. The choice is
  kept in the browser, so it applies before signing in, and differs
  between screens.
- **Theme, fonts and text size**: each profile's own, kept on the server
  ([accounts.md](accounts.md#appearance)), so they follow it to every
  browser, phone and TV. The client draws them from `/api/v1/me` as soon
  as a profile is chosen, and switches them with the profile. To draw them
  before the server answers, it keeps the last profile's in local storage
  and applies them in the theme script, before the page draws; the
  server's answer wins when they differ. Sign-in, "Who's watching?" and
  setup, before any profile, use Bosh's own. A theme, font set or text
  size the client doesn't know (from a newer server) draws as Bosh's, or
  Standard. The logo in the app follows the theme; before a profile it is
  Bosh's green. A change on
  another device arrives on the event stream and redraws the page, and a
  picture changed there shows in the user menu at once.

## The installed app

- **A service worker** keeps the client's built files (the page, its
  scripts and styles, fonts, icons: every file of the build, the pages
  loaded on demand among them) for the build it came with, and answers
  for them when the server doesn't (`web/worker/sw.ts`,
  `web/src/offline/keep.ts`). Files named by their contents come from what
  it kept; the page and the others from the server while it answers, the
  page asked for while the worker wakes (navigation preload), so opening
  isn't slower with it. API
  requests, streams, pictures and the Jellyfin-compatible API go to the
  network as if it weren't there, and it keeps none of their answers. The
  kept screens ([Kept screens](#kept-screens)) stay as they are, in local
  storage.
- **Opening offline**: when the page can't be had from Bosh itself, the
  worker gives the kept page, marked as opened offline, and the app is
  its Downloads alone ([Offline downloads](#offline-downloads), "Opened
  offline"). "Can't be had"
  is no answer at all, an answer not begun within 5 seconds (a weak
  signal), a `5xx` (a reverse proxy's 502 with Bosh down), or a `404`
  while Bosh's own address, asked then, has no answer of Bosh's either
  ([api.md](api.md#errors); a proxy with
  nowhere to send it; a sign-in proxy that answers there counts as an
  answer). A captive
  portal on a train's Wi-Fi shows as no answer: it can't answer for a
  secure address, the only kind the worker runs at, so the browser refuses
  its certificate. Anything else that answers at Bosh's address is passed
  on as it is: a sign-in proxy's redirect or password prompt, another app
  the proxy serves beside Bosh, the API's or media's answers. Opening an
  address of the API's, the Jellyfin-compatible API's among them (a link
  to `/Items/…` opened in a tab), is passed on however long it takes,
  never answered offline. With no page
  kept yet, the network's answer is waited for, however long. For a minute
  after opening offline, the build's other files come from what's kept
  first, so the page isn't held up asking the server again.
- **Switching in place**: while browsing, the client checks Bosh every 10
  seconds and on a change of connection. If its own `/api/v1/server`
  doesn't answer within five seconds (a proxy error or portal page
  doesn't count), the server bar says so over the page. At the second
  failed check in a row, a device that keeps downloads switches to
  Downloads alone; elsewhere, as on a TV or over plain HTTP, the page and
  the bar stay. A failure within five seconds of the first isn't a second,
  as a change of network can set off two checks at once; one more than half
  a minute after it is a first again, as when a laptop wakes. Setup and
  Settings → Backups handle restore restarts themselves. Once Bosh
  answers and says who's signed in, the full app opens on the page the
  person left, scrolled where it was, or on Downloads if the app opened
  offline. The
  same person keeps the screens they had, asked for again; another sees
  none of them, and starts on Downloads. If Bosh is gone
  again before it says, the app stays on Downloads until the next answer.
  A playing download carries on either way, even across repeated changes.
  The switch waits until the person leaves the player.
- **Updates**: the browser asks for the worker's script on each opening,
  never from its cache, and a new build's worker fetches its build in the
  background. It takes over at the next opening, once no page of the old
  build is open, never under a page in use, and only then drops the build
  before it. Until a new build is wholly kept, the old one stays, so the
  app opens offline whatever version the server moved to meanwhile.
- **Where it's registered**: only in a secure context (HTTPS, or
  `localhost`), and only by the built client, once the page has loaded,
  so keeping the build doesn't slow the first opening. Over plain HTTP the web
  client registers nothing and works as it always has.
- **Its scope** is the client's own (`/`), and the server sends its script
  (`/sw.js`) asked about each time (`no-cache`) under the page's Content
  Security Policy, so what it fetches is held to the server too.
- **The manifest** (`web/public/manifest.webmanifest`) has Downloads as a
  shortcut.

## Offline downloads

A converted copy kept inside the app, in the browser's private storage
for the site (the Origin Private File System), to play with no server: on
a flight, on a train, in a cabin with no signal. Never a file handed to
the device: no `download` link, no save dialog, nothing in its Downloads
folder or Files app. A download is asked for on a device, for itself or
(where the profile may send them) another of the account's devices, and
collected by the one it's for; the queue, converting, sharing and the check-in are
the server's ([playback.md](playback.md#converted-downloads)). The
screens are DESIGN.md's ([Downloads](../DESIGN.md#downloads)); the code is
`web/src/downloads/`.

- **Where it shows**: Download on a film's page, a season and an
  episode, where the profile's limits allow downloads and conversion
  (`/api/v1/me`'s `profile.downloads`) and the copy is available. Only a
  secure address (HTTPS, or `localhost`) keeps them on this device. At a plain `http://`
  address (the one [on this network](remote.md#one-address)), nothing is
  kept on this device, but Download and the Downloads page still show,
  sending to and following the profile's other devices; on any device but
  a TV (a page at plain HTTP can't tell whether its browser would keep
  them), the menu and the page (in place of the install tip) say "Downloads to this device need Bosh's address",
  with a link opening the same page there (before it's set, that an
  administrator sets it up). A TV says what it says at HTTPS. The Downloads page and its entry in the
  sidebar and the phones' bottom bar (after My List) show wherever
  Download does.
- **Who may download where** (built, DL4d;
  [accounts.md](accounts.md#downloads)): the profile's three permissions
  decide it. Download on set to Off takes Download and the
  Downloads page away, as does a list of chosen devices that holds only
  Jellyfin apps (they download for themselves, never in Bosh). Where the profile may not download to this
  device, the page is as where this device can't keep downloads (Other
  devices alone, under a panel saying where it may). Devices are the
  account's: this device collects every profile's downloads for it, so
  no one waits on a profile switch, and the page shows each only to its
  own profile. A profile that manages the account's downloads gets
  **Mine** and **Everyone** on both tabs (each row in Everyone naming its
  profile, and removable), and is the only one with Rename, Remove
  device and Remove downloads once watched. With directional navigation,
  Left from Mine returns to the Downloads sidebar link when visible.
  Segmented controls that opt into this exit use the leftmost enabled
  choice. Desktop Tab and pointer entry keep native radio behavior.
  The storage panel splits
  Bosh's use by profile for one who manages, and into "Yours" and
  "Other profiles" for anyone else. Opened offline, it gives only what the
  profile's own take, "3.4 GB used by your downloads". Open the panel from the device name and
  free space. Start expanded under 2 GB free. On touch screens show a play
  mark on every playable download.
- **Two tabs**: This device (`#downloads`, the default) and Other
  devices (`#downloads/other`), also in Safari on an iPhone or iPad
  outside the Home Screen app where the profile may download on it, This
  device then showing the steps to install. Offline there's only This
  device, and where this device can never keep downloads (a TV's browser,
  a browser without the storage), or the profile may not download here,
  only Other devices; neither has the tabs. The browser demo opens
  Downloads on Other devices from any link but This device's own, to show the sample
  household's downloads, without the panel on why this browser can't keep downloads.
- **Other devices**: each of the account's other devices that keep
  downloads (for a profile that doesn't manage, those it may download to
  and any holding its downloads), with what it holds of the profile's
  (every profile's, in Everyone), as at its last check-in
  (`GET /api/v1/conversions`, the devices' names and when each last
  checked in from `GET /api/v1/devices`; a device checks in only when
  Bosh opens there, so each says the view is as of then): a section per
  device with its name, when it last checked in and, behind ⋯, Rename and Remove, then each download's state and progress
  (queued, converting, ready, downloading, waiting after its file was
  cleared, on the device, failed), and × to cancel or remove
  one (`DELETE /api/v1/conversions/{id}`, with Undo until the page is
  left; one on the device goes at its next check-in, and the row says
  so; one canceled that reaches its device first stays there, its row back
  as it was, and that's said: "Tenet had already reached iPad.");
  offline, none of it, as it's the server's.
  A failed download offers
  **Try again** for the current profile when it can still send to that
  device. Wherever it's offered, the server asks for the same again
  (`POST /api/v1/conversions/{id}/again`): the destination, quality,
  audio and subtitles first asked for, whatever this device kept.
  Refused, on this page, the server's reason (or that it can't be
  reached) takes the place of why it failed, in its row on either tab,
  and is announced once: until Try again is pressed again, or the row
  changes or is cleared (decided by the owner, #492). Focus stays on Try
  again. One that's gone goes from the list, and that is
  only announced.
- **Removing a device** (built, DL4b and DL4d): Remove on each of Other devices'
  headings, for a profile that manages, asked first, forgets it
  (`DELETE /api/v1/devices/{id}`): its downloads end, every profile's
  (the dialog says how many of whose), and go from it when it next
  checks in, where it's added again as a new device, on no profile's
  list of chosen devices.
- **Jellyfin apps** (built, DL4d): last on Other devices, for a
  profile that manages, the Jellyfin apps the account signs in to (from
  their sign-ins), each with when it was last used, Rename and Remove.
  They hold none of Bosh's downloads, so nothing else lists them; they're
  chosen in a profile's limits ([accounts.md](accounts.md#downloads)).
  Removing one signs it out, as ending it in Apps and devices does, and
  takes it off every profile's list of chosen devices.
- **Renaming a device** (built, DL4b and DL4d; WQ4): Rename on This device's name,
  for any profile (the browser it's using, the same name as Account → Apps
  and devices → This browser), and on each of Other devices' headings, for a
  profile that manages, sends the name chosen
  (`PATCH /api/v1/devices/{id}`; the field left empty, or the device's
  own name typed, sends `null`, which goes back to the device's own),
  which the device's own `PUT` doesn't replace. Two devices with one
  name, until one is renamed, each add when they last opened Bosh
  ("iPhone · Bosh app (opened 3 weeks ago)") wherever they're named: Other
  devices' headings (the line under each then leaves the time out), the
  Download menu's devices (there on a line of their own under the name,
  "Opened 3 weeks ago", with Rename for a profile that manages), the
  names of its buttons, Activity's queue, sentences that name them;
  not the Download control's few words ("On Mac"), where the menu under it
  says which.
  Where the times match too, each is numbered by its id, so it keeps its
  number from one look to the next, and Other devices lists them in that
  order, in the places they have between them, other devices keeping
  theirs: "(2nd, opened this minute)". This device is never numbered nor
  counted among them, since it's "This device", unless it can't keep
  the profile's downloads now, which lists it there too. There's no record of when a device
  was added to number them by.
- **Who sees Rename, Remove and "remove once watched"**: only a profile that manages the account's downloads and
  devices, as the devices list says (`may_manage`); for the rest they
  aren't there, and the server refuses them anyway. Remove's question
  says what ends from the list's counts: "Its 10 downloads end: 4 of
  yours and 6 of Robin's" (a manager's alone; the others see only their
  own), and Other devices' heading shows the total. A manager's Other
  devices also lists the other profiles' downloads, each with its
  profile's name, and cancels or removes them (the list's `others`).
- **Every profile's, collected**: a check-in's `others` are kept for their own
  profiles and shown only to them; This device's space says "3.2 GB
  yours, 5.1 GB other profiles" from `others_bytes`.
- **Where a download goes**: the Download menu lists this device where the list says the profile
  downloads there (`may_download`), and the others it downloads to only
  where it sends downloads (`may_send`); each ask says the device it
  comes from (`from`).
- **The Download menu's Subtitles** shows what the download will have
  over the audio chosen, as the server says (`download_usual`; for a
  season whose first episode has none, `GET /api/v1/conversions/usual`),
  "Unknown" for those with no language named and "English · Forced" for
  forced ones, apart from the English that can be picked. Only what's
  picked is sent: left alone, the server chooses for each episode; Off
  sends none (`subtitles: []`), also where it shows because the server
  couldn't be asked.
- **Picture subtitles picked at Original**, or audio that would come
  with some burned in, leave Original for the size suggested, and what
  was picked stays: the copies the server takes for it have it. Only the
  subtitles can be missing from a size's copy, with no audio picked and
  one that sounds otherwise: the download is then asked for from the
  original's copy (`copy`), at any size. For several episodes at once,
  whose copies the server chooses, the size is instead the one suggested
  where its copy has them, else the largest whose copy does, going by the
  first episode; else the size suggested, without them. Text subtitles
  aren't burned in, and leave Original as it is.
- **How long a conversion has left** (`left_ms`) follows its percentage
  on the lines that say it, once the server knows: on Downloads, in a
  title's menu and in Activity's queue.
- **Why it failed**: the server's reason. A device reports only that it
  failed (`device`): where it had collected it (`collected`), the file is
  gone from its browser's storage; where it hadn't, a part never matched
  its hash. The line says which.
- **Download to another device**, in the menu of a title or a season with
  downloads, opens the chooser in the list's place, with Back to the
  list; what's picked is kept until the menu closes.
- **Opened before the downloads are known**, the menu waits for them, its
  heading focused, then shows the list, or the chooser where there are
  none or the server can't say.
- **Answered late**: what's done in the menu (Try again, ×) closes it once
  the server answers, but not where it was closed, opened again or turned
  to the chooser meanwhile. What was refused is announced where its row
  isn't there to say it.
- **A copy another device is to remove** (`removing`) is said to be
  removed on its title until that device next opens Bosh (decided in
  #492), or is itself removed from the account: "Removed from iPad" on the control, where nothing else is there,
  coming or failed, and "Removed · it goes when Bosh opens there" in the
  menu's row and on Other devices. The title doesn't count that device
  among those it's on, and it can be downloaded to again; there's nothing
  more to remove. A failed one that device is still to remove (the profile
  lost the title, say) is the same once cleared, and what's announced is
  when it goes, not that it's cleared; a season's, where any is. Once
  cleared it no longer shows as a failure. On this
  device it goes at once, unless it can't keep downloads any more: it
  doesn't check in, so it's said and listed as another device's is.
- **A season's menu** lists every device with some of it, one where every
  download failed too ("2 failed"): Try again asks for each again, one by
  one, as the Downloads page's does, and × clears them. One the server
  refuses stays as it was, with why, and the others go on. Where every
  one asked for failed, on every device, its control says "Download
  failed", as a title's does (decided in #492). A device's share
  can be ended from it, this one's too: × cancels what's on its way there,
  leaving any that arrives meanwhile and saying how many it canceled, and
  the trash can, asked first, removes what's there, from another device the
  next time Bosh opens on it. Both are the profile's own downloads alone,
  and do nothing while a switch of profile is asked for. × in a title's
  menu leaves one that has just arrived too, and says so in the same words
  ("… this device." for this one), or, where it failed or was gone instead,
  "Tenet was no longer on its way to iPad."; a season's counts those it
  canceled, or says "Nothing was still on its way to iPad." × under Coming to this device, on the
  Downloads page, does as a title's.
- **An older device of the same name**: a browser whose storage was cleared
  comes back as a new device, leaving its old record. On Other devices, a
  profile that manages the account's is told in the older one's section
  that another of its name is in use, with Remove, which asks as its
  menu's does. It's only suggested, and only where all of this holds: Bosh
  hasn't opened there for 30 days; another browser of the same name opened
  within 7; and nobody named either. So two phones in use are never
  suggested, nor any device by itself removed.
- **Where this device can't keep downloads**: a TV's browser, which
  keeps nothing; Safari on an iPhone or iPad outside the Home Screen app,
  which clears a site's storage; a browser without the private storage,
  file writing, hashes and a service worker. Download sends one to
  another device, and the Downloads page has nothing of its own: no
  storage, no list of this device's, nothing played; Other devices alone,
  but in Safari where installing would let the profile download here,
  where it's a tab beside This device's install steps. In this
  device's place, what it can do: in
  Safari on an iPhone or iPad, the steps to add Bosh to the Home Screen
  (Share, then Add to Home Screen, then open it there); on a TV, that it
  can't, and to send downloads to a phone, tablet or computer; in a
  browser without the storage, to open Bosh in a current browser. It
  doesn't say what it is to the server (`PUT /api/v1/devices/{id}`) or check in.
- **Installing**: where downloads work without installing (Chrome and
  Edge on a computer, Chrome on Android, Safari on a Mac) and the app
  isn't installed in this browser (`display-mode: standalone` doesn't
  match), the Downloads page shows a tip under the storage: installed,
  the browser is less likely to clear downloads. **Install** opens the
  browser's own prompt where it offers one (`beforeinstallprompt`, kept
  from when it fired); Safari on a Mac gives its step (File › Add to
  Dock), and says the Dock app keeps downloads of its own, since it has
  its own storage; a browser with neither shows none. Put away, or installed
  (`appinstalled`), it isn't shown in this browser again (kept in its
  storage).
- **Choosing**: the sizes the server makes it at (the work's `downloads`,
  [playback.md](playback.md#converted-downloads)): the ladder's (1080p,
  720p, 540p, 360p; never bigger than the copy), each with its size
  estimated from the bitrate the server gives and the length; first,
  where a copy offers it, the original, "Original · 1080p", gone while the
  subtitles chosen are pictures in its copy, as the server says. Where a copy is in HEVC, the sizes are those of
  the device chosen (`GET /conversions/sizes`), Original among them only
  where it plays HEVC; the work's own stand in where they can't be had, and
  Download waits until they're known. Which copy it takes is the server's to say,
  for each size and for the audio and subtitles picked (`downloads_for`):
  the sizes, the one suggested among them, are those of the copies that
  what's picked takes. Audio lists every language of the work's copies
  that asking for would get, and Subtitles those that come with the audio
  picked. What's picked stays where the next choice's copy has it, and is
  let go, as the menu shows, where it hasn't: French audio from another
  copy leaves out subtitles only the first one had. A season goes by its
  first episode. A season's rest is asked for at the
  original where any of its downloads is one (the rest may have fallen
  back to the ladder), sized from the originals made so far. The one suggested is the largest that fits this
  screen's long side in real pixels and decodes smoothly (the Media
  Capabilities API, `decodingInfo` with type `file`), one step smaller
  where the device has room for fewer than five such files; for another
  device, 720p for a phone and 1080p otherwise, by its name. The original is
  suggested instead where it's offered for that device and is no larger
  than that size (decided by the owner, 2026-12-25), a season's by its
  first episode's sizes, as the rest; not for this device where it says it
  doesn't decode that picture's size smoothly. A size picked stays ahead of it, and
  so do the languages picked, or the profile's usual, where only the other
  size's copy has them. Then the
  device, among those the profile may download to: this one, then, where
  it may send, the account's others (no "any device",
  `"any"` gone; one device alone is said, not chosen; with none from
  here, the menu says why and where it can). A download asked for from a
  menu drawn before the profile's permissions changed is refused, and
  the menu says so and offers what's left. Then the audio and
  subtitles, the profile's usual choices first.
- **This device** says what it is (`PUT /api/v1/devices/{id}`, its name
  as "iPhone · Bosh app" or "Mac · Chrome") where it keeps downloads,
  with the playback device id it already has, and which HEVC it plays
  (`decodes`): asked of a file as a download is, an MP4 tagged `hvc1`, not
  of streaming. `decodingInfo` with type `file` must say it's supported and
  smooth at 4K and 60 frames a second; without it, or with no answer in 3
  seconds, `canPlayType` must answer "probably". It goes on
  checking in where the profile may no longer download but still has
  downloads here, so the check-in removes them.
- **Checking in** (`GET /api/v1/devices/{id}/downloads`): as the app
  opens, comes back online, is shown again, when the event stream says a
  download changed (`conversion_changed`, unless only how far it has
  come changed, `progress`), when the service worker
  filed a file, and as a stream ends in this tab: closed, played to its
  end, ended by the server, failed for good or left for what's next, once
  the server has answered its stop. That one is only where something of the
  profile's is kept here, and nothing waits for it: a file coming in stops
  at its next chunk for it and goes on after, and in the full player, with
  no page behind it to collect, none starts coming in. A stream that ends as
  the tab closes or Bosh goes out of reach is heard of as Bosh next opens or
  answers. What was played offline goes first. Then it does what
  the check-in says, one download at a time, oldest asked first:
  collects; keeps (renewing, for a profile with an offline limit, how
  long it plays here); removes. One the server says is here but isn't
  (the browser cleared it) is reported `failed` (`device`), so the person
  sees what went and can try again. One whose offline limit ran out plays
  again from the check-in that renews it; one the check-in no longer
  names (canceled, its device forgotten) goes. A device the server no
  longer knows (removed elsewhere) says so again, as a new one.
- **Coming in**, one at a time, oldest asked first: the one being
  collected shows how much has come, the rest "Waiting" until it's done.
  If the first file needs more space, a later file that fits still says
  "Waiting" and does not ask the viewer to remove a download.
  An episode outside its show's group, and the dialog that removes one,
  name it by its show and code ("Slow Horses S5 E1").
- **During conversion**, the device checks in every three seconds while
  downloads wait. It can start taking complete chunks before it knows the
  final size. Each check-in gives the hashes in order and identifies the
  conversion attempt. The page keeps showing conversion progress. A partial
  file never plays or appears as a finished download. Without a storage
  estimate, room for the available chunks or a browser lock to keep tabs
  from writing over one another, the page waits for a finished file.
  An interruption leaves the checked chunks in place. Reopening or
  reconnecting resumes where they end. If the attempt changes, the device
  discards its chunks even when the first ones have the same hashes.
- **Collecting**: in `Range` requests of the check-in's chunk size at the
  keyed address, each chunk checked against its SHA-256 before it's
  written, one stored file per chunk, so a cut resumes from the last
  whole chunk and nothing is written twice. A chunk that doesn't match
  is asked for again, three times at most; then the download is reported
  `failed` for a finished file. A bad early chunk can still be collected
  from the finished file. Only the final manifest gives the device the
  length and all the hashes. It checks stored chunks against these, takes
  any missing bytes, collects the WebVTT subtitles, then reports the
  attempt `on_device`. It waits for acceptance or a subsequent `keep`
  before allowing offline play. The
  film's poster, or the episode's still and the show's poster, are kept
  with it, with its title, show, season and number, length
  and resume point, for the page and the player offline.
- **Background Fetch** where the browser has it (Chrome and Edge, on
  computers and Android): the page gives the browser the finished file
  or a range starting after the chunks it has. The browser carries on with the app closed and shows its own progress; the
  service worker files what came as checked chunks, and the next
  check-in finishes it. The browser holds what it fetched in the site's
  storage until then, so it's used only where there's room for the
  remaining bytes twice. If the browser refuses, the page resumes itself. Elsewhere, and on iPhone and iPad, files come only while the
  app is open.
- **Room first**: before fetching, the file's size against what the
  browser says is free (`navigator.storage.estimate()`); short of room,
  it waits and says so, rather than failing partway. The app asks the
  browser to keep its storage (`navigator.storage.persist()`); where it
  won't, the page says downloads may be removed when the device is
  short of space.
- **No expiry**: a
  download stays here until it's removed, here or from another device,
  or a change in what the profile may see removes it at the next
  check-in.
- **The offline limit** (built, DL4b and DL4d): for a profile whose limits set
  one (an age limit or a PIN, and "Play offline for" 1 to 30 days), each check-in gives until when its downloads here play.
  Offline, On this device says until when; past it, they stay but don't
  play, and say they play again once Bosh is reached. Reaching Bosh
  starts it again.
- **Remove downloads once watched** (built, DL4b and DL4d): this device's
  choice, for every profile's downloads here, off unless turned on, a
  switch in the storage panel for a profile that manages (anyone else
  is told, where it's on), kept by
  the server with the device (`PATCH /api/v1/devices/{id}` with
  `{ "remove_watched" }`). On, a download played here past where it
  counts as watched is removed from this device and reported removed.
- **Removing**: one row's ×, a season or all, from the page or a
  control's menu. A season, all, and another device's copy from a title's
  or a season's menu ask first (decided in #492). Online it goes from here, is canceled on the server
  and reported removed; offline its files go at once, after asking, and
  the server is told at the next check-in. Where the server can't be
  reached or fails as it's told, the removal is kept on the device and told
  again every 30 seconds while Bosh is open there, also after a reload,
  until the server has it or knows no such download: as the download's own
  profile, or as one that manages the account's. Another device's
  download is removed when that device next checks in.
- **Failed ones asked for again**: once a season, or the rest of it, is
  asked for on a device, the profile's failed downloads there of the
  episodes asked for go, as Try again's does: the server removes them as it
  makes the new ones, one still on its device included, which then isn't
  listed as going. One the server refuses to start keeps them. On this device, a season counts as downloaded what's still kept
  here, as its size does, whatever the server last heard: one the browser
  cleared is among the rest to download.
- **Signing out** sends what was played offline, while the session
  lasts, then removes the account's downloads from the browser, and the
  app opened offline shows none.
- **Someone else signing in** on the browser, however the session before
  ended, removes the downloads of any other account kept there and asks about
  notifications again. Someone else is another account, by its id: each
  download keeps its account's, and the browser notes the one last signed in,
  until it signs out.
  The same account signing in again, or another of its profiles, keeps both,
  and so does a sign-in that's refused or waits for its second step.
  - It's seen to whenever the server says who's signed in: every way of
    signing in, another tab's sign-in, and Bosh opened again.
  - The other account's downloads are out of sight at once, opened offline
    too. They're removed once the server has said again whose session it is;
    until it can be reached they stay, unseen.
  - What was played offline and not sent yet stays, for its own profile to
    send if it signs in there again, but for one whose copy was never told
    (Progress offline, below).
  - Notifications turned on in a browser that noted no account are taken as
    the person's own.
- **Opened offline**: the app is Downloads alone, for the profile last
  used in this browser: the sidebar holds the logo and Downloads, any
  other address comes back to it, and there's no top bar or bottom bar.
  A line says the server can't be reached; what's coming stays, paused,
  and other devices' downloads aren't listed. Downloads open with no PIN
  asked, since the server can't check one; Account → Profile → PIN says
  so for a profile with one. Another profile's downloads stay stored and
  show once online and switched to. Nothing says they're there: the storage
  panel leaves out the room they take, and Remove all is the profile's own.
  - The profile last used is noted whenever one comes into use (Bosh
    opening, "Who's watching?", a switch in any tab), whether or not it
    downloads. With no downloads of its own, it's told there are none yet.
  - Until one is chosen after signing in, it's still the account's last one
    here. If there's none (a first sign-in, or one after signing out or
    after someone else), nothing shows.
- **Playing offline**: the player plays the stored file (its chunks read
  from storage as one `blob:` address), with seeking, and the WebVTT
  subtitles kept beside it as its text tracks, styled, kept above the
  controls and limited at one time as [streaming's](#the-player) are.
  Its play-mode badge reads "Downloaded · 720p" and opens nothing;
  Settings has Playback speed and Quality as a fact, with no How it
  plays, and Stream instead while Bosh answers (in the online app);
  there's no queue. Audio and subtitles list only those
  downloaded with it. Next is the next download of the show on the
  device; at the end, that, else as [Autoplay and a
  download](#offline-downloads) says (opened offline, a film's end goes
  back to Downloads).
- **Play and a download** (built, DL11; the owner's decision in #492):
  where this device keeps a download of what Play plays (a film, or the
  episode a show's or a season's Play starts), and it plays (not past its
  offline limit), Play on the work's page plays it while Bosh can't be
  reached (the browser offline, or the server bar saying the server is
  out of reach) and away from home (built, DL12): who is signed in says
  whether the request came from the home network (`server.home`,
  [api.md](api.md)), and is asked again on a return to the window, on
  coming back online and when the server answers again after it was
  lost, so a change of network is noticed without a reload. Then Play
  says so, "Play · downloaded" ("Resume S5 E4 · downloaded"), and plays
  the download from where this device got to where it hasn't sent that
  yet, else from the later of where it got to here and where the page
  says it got to (watched on another device since it was downloaded; the
  server's place doesn't say when), or from the start (From the start),
  even where the server last said no copy could be reached. At home with Bosh reachable it streams, as before;
  where home or away isn't known (the offline app), as at home. The ▾
  offers the other: "Play the downloaded copy" (or "Resume…", with its
  size, "Downloaded · 720p") where Play streams, "Stream" where Play
  plays the download, Bosh can be reached and a copy there plays (on a
  show's page, one of the episode Play starts; the
  owner's choice: while Bosh can't be reached, the ▾ offers no Stream). Casting always streams: Play going
  to a device never plays the download. A TV keeps nothing, so its Play
  is unchanged. Downloads' rows follow the same rule, playing from where
  it got to here. The download plays at `/play/{work}/downloaded`,
  in the player for downloads ("Playing offline", below), which stops
  whatever streamed; leaving goes back to where it was opened from.
  While Bosh answers (`/api/v1/server`, asked every 10 seconds), its
  Settings offers **Stream instead**, from where it is.
- **Autoplay and a download**: in the player for downloads, while Bosh
  answers, an episode's end plays the next episode that plays (later in
  the season, else the next season's first): its download where it's
  kept here, else its stream, so none is skipped for being missing here.
  With Bosh out of reach, the show's next download kept here; with none,
  it stops, the picture giving way to "Nothing more of Slow Horses is
  downloaded here, and Bosh can't be reached." (Play then does nothing.)
  A film's end leaves. Leaving goes back to where it was opened from
  (a work's page, Downloads), or, opened at its address or by the
  streaming player's autoplay, to the work's page; so does a stream
  started from it. In the streaming
  player, autoplay's next title plays from its download where one is
  kept here and Play would play it: away from home, or with the browser
  offline, at once and without asking the server; else
  the server is asked first, and the download plays where it doesn't
  answer. It starts where the stream would (below), by what the server said
  as Up next appeared (not from the small player in a
  corner, which streams rather than take the page over); else it
  streams, as before. A player opened at its address reads what's kept
  here itself. Stopped offline, once Bosh answers it goes on to
  what's next; with Bosh answering and nothing after it, it leaves.
- **Where a download reached in turn starts** (what follows a download, a
  queue's title played from its download, a show's Play): where the stream
  would ([catalog.md](catalog.md#next-up)), so one left part way the first
  time resumes, and an old rewatch's place is passed by. What was played here
  and not sent yet is this viewing's place, unless that finished it. While
  Bosh answers, its word goes, asked as the title is come to (for 2 seconds).
  With Bosh out of reach, in an app opened offline, and for a show's Play,
  the download goes by what the last check-in said of
  it (its resume point, whether it was watched, whether a queue would begin
  it, and where it counts as watched), whether it was finished here since,
  and whether the episode before it was just finished. A stream that ends in
  this browser has it check in; what's watched on another device since, or
  played from here on one, isn't known until it next does.
- **Progress offline**: where it got to and how long it played, kept in
  IndexedDB as it plays, and sent at the next check-in
  (`POST /api/v1/devices/{id}/played`) with when it was watched, so the
  server keeps the newer of what it has and what's sent. One collected
  from another profile's session is told its copy at that profile's
  check-in, removed or not, and sent once it has it; a play whose
  download is forgotten with no copy told is dropped, as the server
  can't take it.
- **Nudges** (web push, [notifications.md](notifications.md#downloads-by-web-push)):
  the ask after a first download to this device, and the switch on the
  Downloads page. Allow subscribes the browser with the server's key
  (`GET /api/v1/notifications/push?device=`) and sends it for the
  profile on this device (`POST`). The Downloads switch changes only
  Push for Downloads ready. Turning off this browser in Account →
  Notifications drops its subscription there
  (`DELETE`) and in the browser. Allow waits 10 seconds at most for a
  worker still installing; with none, it's sent at the next opening. As
  the app opens, with nudges on and allowed, it's sent again each time
  (the server keeps the same one as it was), so one that lapsed there
  holds again, and one made with another key (the server's made anew) is
  made again. Signing out drops it, on the server while the session
  lasts and in the browser, and the next person to sign in here is asked
  afresh; a sign-out that fails puts it back. Someone else signing in with no
  sign-out before does the same ([above](#offline-downloads)). The answer is the
  browser's, not a profile's: switching profile keeps it, and the
  profile switched to is subscribed too at its opening (the server keeps
  one for each); turning it off turns it off for the browser. The service worker, where the browser changes the
  subscription (`pushsubscriptionchange`), makes it again and sends it
  for the session's profile and the device it keeps for nudges (in
  IndexedDB, while they're on). A push is always shown, with the
  server's words and tag, so a newer one replaces the one before for its
  device and profile and alerts again; one that can't be read still
  shows "Bosh". A tap shows Bosh open already, the focused window first
  (on any page, the player's too; never a tab of the API's or a file's),
  and takes it to the story’s destination. A download reminder opens
  Downloads, which checks in and collects. With no window
  open, it opens Bosh there. A Background Fetch's own notification,
  tapped, does the same. No Background Fetch starts from a push itself
  ([notifications.md](notifications.md#downloads-by-web-push) says why);
  on Android the tap's check-in hands the files over.
- **A subscription the server refuses** turns the switch back off,
  saying why under it (DESIGN.md's Nudges; DL4b).
- **One address**: downloads belong to the address they were made at, as
  the installed app, passkeys and push subscriptions do, so the household
  uses Bosh's address at home and away, and the server checks it reaches
  home directly ([remote.md](remote.md#one-address)). The address on
  this network keeps working, for a TV or an app at home, and where
  downloads are asked for there, they say they need Bosh's address.
- **As private as the device**: the converted video in the browser's
  storage for the site, not encrypted beyond what the device does, and
  reachable by anyone using that browser profile. Each profile's
  downloads are kept apart (the page and the player read only the
  profile's), and the chunks' addresses are keyed, one download of one
  profile's, expiring; no token is kept.

## Signing in

- On TV, the sign-in card is centered in the visible window. Focus waits
  for the first available sign-in method before the invitation link.
- If reading the invitation or the sign-in options fails, the invitation
  heading and a link back to sign-in frame the problem and retry action.
- **Incompatible invitation**: when Bosh cannot read an invitation's limits,
  the page says another version made it and asks for a new invitation.
- **Sign-in page**: Bosh's logo in the sidebar's place, and a heading
  naming the server ("Sign in to Living room server"; just "Sign in" until
  setup names it), on a card over plain night. Administrators can turn on
  **Show artwork behind sign-in** in Settings → Server. Anyone who opens the
  page can see the backdrop. Bosh picks one from recent titles every profile
  can see, or keeps plain night if none qualifies. The card offers sign-in name and password, with the
  other ways in above them, set off by "or": "Continue as" the account
  Tailscale's user is linked to, on a device straight on the tailnet; the
  single sign-on provider's button where one is set up; and "Sign in with
  Tailscale" on another device on the tailnet
  ([accounts.md](accounts.md#single-sign-on)); then two-step where it's
  on: a 6-digit code, or a recovery code instead. What the provider or
  Tailscale answered (not linked, not in the group, turned away by the
  provider, refused, can't be reached, a tagged or shared-in device) is a notice above them, saying
  what to do.
  - One message for a wrong name or password, never saying which; the
    password is cleared and the name kept. Too many tries says how many
    minutes to wait; a busy server says to try again in a moment; a server
    that can't be reached says so. While signing in, the button shows it
    and the fields can't change.
  - No "remember me": a line says the browser stays signed in for 30 days
    after its last use. No reset link either: "Forgot your password? Ask
    an administrator to reset it."
  - **Two-step sign-in**: after the password (or the provider, or
    Tailscale, for an account with a password), a second screen asks
    for the authenticator app's code: one numeric field, formatted as
    typed (`123 456`), `one-time-code` for the browser to fill, with Use
    a recovery code beside Continue, which takes the recovery code's
    letters and dash as typed. A wrong or reused code is said beside the
    field and cleared; too many says how long to wait. A passkey the
    server couldn't check (it failed, or can't be reached) says that and
    why, apart from one that's refused, and the same button tries again. With the app
    stopped after 100 wrong codes in a row, only a recovery code is
    asked for. Once a code or a passkey is sent, Back waits for the
    answer; left another way (the browser's Back, a remote's), the page
    signs that sign-in out again when it's answered, and the next
    sign-in there waits for that. Signed in with a
    recovery code, a screen says how many
    are left; after the app stopped, that someone may know the password,
    leading to Account → Sign-in. A sign-in left waiting too long goes
    back to the password, saying why. A provider's sign-in goes on where
    it was going once the code is taken
    ([accounts.md](accounts.md#two-step-sign-in)).
  - **Required, at the next sign-in**: an account without a second step,
    on a server that requires one, sets the app up before anything else,
    on the sign-in page's card, as the code step is:
    its QR code (drawn in the page) and key, its first code, then ten
    recovery codes with Copy and Print (Print shows only the codes; no
    file is saved). Sign out is the only other way. An administrator
    without it, once Bosh is on the internet, is offered it at each
    sign-in instead, with Not now.
  - **Password sign-in off**: the provider's button leads, alone with
    Tailscale's, and no password form or "Forgot" line shows; on the
    home network, a quiet "Sign in with the owner's password" opens the
    form for the owner ([accounts.md](accounts.md#password-sign-in)).
  - Fields carry `username` and `current-password` for password managers,
    and the password can be shown. **Sign in with a passkey** where the
    page is open at the address passkeys belong to
    ([accounts.md](accounts.md#passkeys)), and saved passkeys offered as
    the name field is focused; elsewhere, a plain line saying where to
    open Bosh to use them (at the address on this network: "Passkeys
    need Bosh's address", with a link to the same page there).
- **Choosing a profile** after signing in, when the account has several:
  their pictures, a PIN where set, as [switching
  profile](accounts.md#switching-profile) says. The last profile used on
  this browser is offered first. A PIN is typed, or tapped on a number
  pad.
- **Invitations** open at their link, headed "You've been invited to"
  the server's name (or just "You've been invited" while it has none):
  choose a name and password, or sign in through the single sign-on
  provider and choose only a sign-in name, or join with Tailscale on the
  tailnet and choose a name and password (Tailscale is never an
  account's only way in), then land in the new main profile. On each
  path, offer an optional email address. Only the [emailed invitation](accounts.md#email-invitations)
  prefills it. Let the person edit or clear it. After joining, they can
  manage and verify it in **Account → Email**. An identity already linked to another
  account is refused, and the invitation still works. With password
  sign-in off, the provider is the only way to join, on the sign-in
  page's card.
- **Quick Connect approval** is a page of its own, Account → Quick
  Connect, reached from Account or by its address (`/quick-connect/<code>`,
  which signing in first keeps) with the code filled in: a warning never
  to approve a code someone else gave, the code, then the app and device
  asking, where from and when, which profile it signs in as (with a PIN
  where switching would ask), and approved, wrong or expired, and locked.
  Looking the code up stays the person's step, even filled in.

## First-run setup

Short, with defaults that work, asking only what can't wait. What belongs
to later moments (relays, reachability for friends, Live TV) is asked then.

1. **Setup code**, from the server's log
   ([accounts.md](accounts.md#first-start)). Below Continue, **Where to
   find the code** opens on request or after a wrong code. Show one way of running at a time, chosen from Docker
   (`docker logs bosh`), a service (`logs/bosh.log` in the data folder)
   and a start by hand (the terminal), Docker first when the server says
   it runs in a container and the service otherwise, until one is chosen
   (kept in the browser); then the line to look for, shown
   as the log prints it with the code marked; and that a restart makes a
   new code. The field shows the code as the log prints it, whatever was
   typed or pasted, a whole log line included. The log also prints a link
   with the code in it, which opens straight at step 2; a link with an
   old code opens step 1 with it filled in. The code is checked on its
   own before the account is asked for (`POST /auth/setup/code`, which
   uses nothing up), and sent again with the account.
2. **The owner's account**: name, password and an optional profile name
   that defaults to the sign-in name; the password's rules listed under
   it and checked as it's typed, errors beside their fields (passkeys come
   later, in Account → Sign-in, once the owner chooses where they belong).
   Signed in as the
   owner afterwards. Offer an optional [account email](accounts.md#account-email)
   that can be verified later. Offer it too when an administrator makes
   an account directly. An invitation's page is laid out the same way.
3. **Your server**: its name, the language for titles and summaries, and
   its country (for ratings and providers' regions), found from the
   browser and confirmed; beside them its time zone
   ([ops.md](ops.md#the-servers-time-zone)), filled in with the host's
   and confirmed: kept as it is, the server goes on following the host's;
   another is set. A host that says UTC (Docker without `TZ`) most likely
   knows no better, so until a zone is set the browser's is suggested
   instead, and set once confirmed; Settings → Server shows the zone in
   effect. A build
   without the project's TMDB key also asks for the owner's here, unless
   the server's environment sets it, with the choice to skip ([scanning.md](scanning.md#project-keys)).
4. **How to start**: **Bring over my Plex server**, which goes into the
   move ([moving-in.md](moving-in.md#the-steps)): signing in with Plex
   and choosing the server take Libraries' place, the server looks
   through Plex during Playback, and Done offers **Choose what comes
   over** first; or **Start fresh**. Your Plex server's foot offers
   Start fresh instead.
5. **Libraries** (starting fresh): a kind and its folders, browsed on the
   server's computer with the folder picker (closed until **Choose
   folder…**, [DESIGN.md](../DESIGN.md#folder-picker)), with **Can't find your folder?** beside the picker in Docker.
   This explains mounts and opens automatically if the top level is empty. More can be added later.
   Here and in Settings, offer only the server's `scan_kinds` when adding a
   library.
   Existing libraries of other kinds stay visible and editable without scan
   controls. On phones, give the name and folder count a row above the controls.
6. **Playback**: show the limits first. Expand them to change them and
   see the hardware encoder and core count
   ([playback.md](playback.md#the-transcoder)). Show failures immediately.
   Ask whether to look for TVs and speakers to cast to, saying what that means
   ([casting.md](casting.md#finding-devices)). Finish setup saves the choice
   to Settings → Network, even without a hardware encoder. Under the choice,
   the step says what Settings → Network does when devices can't reach the
   server: it listens only on its own computer, or runs in Docker without
   the host's network.
7. **Done**: a moment to arrive, saying the server is ready and what
   happens next, then Home when the owner chooses: with the first scan's
   progress (files ready so far, then out of the total, then the time
   left when known) and, for a move from Plex, the move's; or, when no library
   was added, Add a library first and the empty Home second. Count only
   scannable libraries. If the library list fails to load, offer Try again.

- **Progress**: the steps are listed in the sidebar under the logo, each
  marked done, skipped or current; on phones, "Step 3 of 6" with the
  step's name. Once the owner's account exists, the later steps can be
  visited in any order, and "Finish setup later" goes Home for the rest
  of the visit (the tab).
- How far setup got (the step last open, those done and skipped, and
  whether it finished) is kept on the server (`/server/setup`), so the
  owner resumes it from any browser; another administrator isn't sent
  into it. Browsers update only the steps they change. The last visit sets
  where to resume, and the last change to the same step wins. Once finished,
  the whole record stays as it was, whatever a page left open elsewhere sends.
  Whether the server runs in a container (Docker, Podman, Kubernetes, LXC,
  systemd-nspawn; not a toolbox or distrobox, which shares the host's
  folders) comes from the server.
- Every step but the first two can be skipped ("Skip for now"), saying
  where it's found later in Settings; the last has only Finish setup,
  which keeps its defaults. Leaving and coming back resumes
  where setup was, naming the steps still to go.
- The setup never asks about relays or being reachable: those come with
  the first pairing ([pairing.md](pairing.md#relays)) or the first need
  to watch away from home ([remote.md](remote.md#setting-it-up)), and Live
  TV with adding a provider.

## Home

- **Arrivals** follow Continue Watching in a compact carousel without a
  synopsis. When there is nothing to continue, the full carousel leads.
  The server picks and orders them ([Home's carousel](catalog.md#homes-carousel)).
  Changing slides keeps the carousel height and the shelves below it
  stable. When the title shown leaves the carousel (watched on another
  screen, say), the one in its place is shown, or the first if the person
  hasn't changed slides, and **Details** keeps focus if it had it. While loading, use the optional `resume_layout` hints on the libraries
  response and its items, then the last row shape saved on this device
  for that profile and library. Only the presence of a row is saved.
  With neither, or with an empty library, show just a heading placeholder. Only the current slide is available to focus and screen readers.
  On TV and desktop, directional navigation skips paging controls.
  Left and Right step through shelf cards or change slides from Details,
  keeping focus on the new slide’s Details link. Left at the start goes to
  the sidebar and Right at the end stops. Up and Down restore the last
  focused card in each mounted row. TV hides the paging buttons and keeps
  the slide count. Desktop retains pointer and Tab access to the buttons.
  Shelf poster titles and facts each use up to two lines. Continue Watching
  has up to two title lines followed by the episode or year and playback
  status. Keep these lines together, with unused space below the caption.
  The whole block keeps the same height across short titles, long titles
  and skeletons. Clip longer text visually and keep the full name
  available to assistive technology.
  On TV the first playable card in Continue Watching gets focus, falling
  back to Details on the featured arrival. While the first-scan strip is
  visible, the featured arrival’s Details takes priority. If loading fails, focus goes
  to Try again. After a successful retry, restore the usual Home focus.
  Leave focus alone if the viewer already moved elsewhere.
- **Rows** as the server composes them
  ([api.md](api.md#screens-the-server-composes)): in
  [catalog.md](catalog.md#home-and-rows)'s order (Continue Watching with
  next episodes, Continue Listening, Because you watched, Coming soon,
  My List, Live TV now, then the administrators' rows, Top Unwatched
  among them from RQ9), and others the server adds; a row type the web
  client doesn't know is skipped.
- **Because you watched** and **Coming soon** (RQ9, built in RQ11): the
  first as a shelf of the library's own poster cards, titled "Because
  you watched Primetime"; the second as a row of episode cards in Continue
  Watching's shape (the still, else the show's backdrop, its poster only
  where it has no backdrop; the show, the code and title, and "Airs
  today", "Airs tomorrow", "Airs Friday" or "Airs December 3"
  in place of the time left, with no play mark), each opening its
  season. Neither has a whole list to open
  ([DESIGN.md](../DESIGN.md#shelf-and-grid)).
- Each row scrolls sideways without a visible horizontal scrollbar and opens its whole list where it has one; Continue Watching
  items can be removed from it (hidden, [catalog.md](catalog.md#peoples-data)).
  One taken off goes at once and stays off while that saves, even if the page
  reads Home again meanwhile or is left and opened again. Focus goes to the next
  card, or to Undo after the last. Undo keeps focus until the card is back, then
  the card gets it. If the person has scrolled the page since, only the row
  scrolls to it. The row stays after an Undo while Home can't be read. When a
  title can't be taken off or put back, the reason is said in place of its own
  Undo, and under another title's, which stays. It goes once it's no longer so:
  the title is taken off again, or leaves or comes back to the row.
- **When a Continue Watching card leaves by itself** (finished on another device,
  say) with focus on it, focus goes to the next card, else the one before.
- **When Continue Watching or the carousel leaves** with focus in it, focus goes
  to the first card of the rows below, else to Continue Watching's, else to the
  page's first control or its heading.
- **Status** in one place above the rows. A move from Plex leads with
  its step and the first scan it waits on as its progress
  ([moving-in.md](moving-in.md#progress-and-the-report)). Otherwise
  Home shows **Getting ready** until the first
  playable feature appears.
  Then a slim strip below the feature names the library being scanned,
  with files ready and time left once known. Administrators can
  **See the scan** in Settings. Lead with the scan with the most left
  until it finishes. Show each visible
  library's completion as it happens and on returning Home in the same tab until
  dismissed. A pairing waiting for confirmation also uses Home's status.
  Show playable arrivals immediately. The featured title leads once
  available and its Details takes initial TV focus on a fresh Home.
- **Nothing on it**, with titles in its libraries: "You've watched everything
  here" once none is being scanned and each library Home shows says every
  title in it is watched (`watch=watched`'s `total` is its `works`), or every
  one that plays now (`available=true`'s `total` is the same with
  `watch=watched`). At least one must be watched.
  Otherwise, as in empty libraries, it says titles appear as Bosh scans.

## Title logos

A film's or show's `logo` picture ([catalog.md](catalog.md#artwork))
stands in for its title where the title sits on night or over art. Draw
what the server sends: its chosen logo, the picture's width and height,
and its `logo_tone`.

- **Where**: Home's carousel, full and compact, and a film's or show's
  page, on every layout and on a TV. The player shows none.
- **A work's page** has no poster; its backdrop leads it
  ([DESIGN.md](../DESIGN.md#title-logos)). On a wide screen the hero spans
  the page's column, the picture under all of it with night over its
  left, and the logo or title as text, the facts, three lines of the
  synopsis (More for the rest), Play and its actions, and the playback
  line sit on that night; the details follow below it
  ([A work's page](#a-works-page)). On
  a phone the picture sits on top, fading into a night band with the
  logo or title and the facts, and the rest follows on the page. With no
  backdrop, the poster blurred and darkened fills the hero. A show's
  seasons are poster tiles, the season's poster with its name, the
  chosen one ringed, when every season has a poster (otherwise tabs).
  Choose artwork and Edit details stay in More.
- **Fallbacks**: the title as text when the work has no logo, when its
  `logo_tone` is `dark` (a dark logo is never drawn over art, nor put on
  a plate), and when the logo fails to load or hasn't come within 2
  seconds; a logo that comes after that replaces the text. An owner's
  choice in Choose artwork's Logo tab, a logo or **No logo**, is the
  server's chosen logo like any other picture.
- **No movement**: the logo's box is laid out from the picture's width
  and height before it loads, bottom aligned where the title's baseline
  is, so nothing below it moves when it comes or when the text takes its
  place. The carousel's height is set by its tallest slide with its logo
  or title, as before.
- **Size**: the same area for every shape, held inside a maximum width
  and height per layout ([DESIGN.md](../DESIGN.md#title-logos)): at most
  500 by 150 CSS pixels in the full carousel, 440 by 112 in the compact
  one, 300 by 104 on phones; 420 by 140 on a work's page.
- **Widths asked for**: the logo is offered to the browser at 480, 720,
  1080 and 1600 pixels as a PNG (`srcset`, with its laid-out width in
  `sizes`), so a phone at 3× (300 CSS pixels) and a desktop at 2× (500)
  fetch 1080, a desktop at 1× fetches 720 and a 1920 TV (500 laid out as 750) fetches 1080; a 4K TV fetches 1600, or the largest the server
  keeps ([scanning.md](scanning.md#fetching)).
- **Screen readers** read the heading's text, which stays in the heading
  while the logo shows; the logo's picture is `alt=""`. The carousel's
  title isn't a link (Details is), so the logo is no stop; on a TV, focus
  lands on Details in the carousel and on Play on a work's page, as
  without one.

## Libraries

- Media libraries have three sections, and movie libraries a fourth,
  **Box sets**. Section names stay on one line. When they overflow, the
  strip scrolls horizontally and keeps the selected section in view.
  On touch screens, each tab has a target at least 44 px tall, extending
  into the strip's padding without shifting the label.
  On a remote, Down from the tabs enters the first shelf with a card to
  stop on; an unavailable poster is a stop, as its page says why.
  Up from that shelf returns to the active tab. Right at the end of a
  shelf keeps focus on its last card.
  Recommended uses the same two-line title and facts areas as Home,
  including while poster shelves load. A library opens on Recommended, from the sidebar, search
  and a work's way back. Playlists uses a single list view. **Recommended** shows its server-composed
  rows, beginning with Continue Watching for a video library and followed by
  one row per featured collection. **Library** browses all items in a grid, and **Collections**
  is one grid of the library's collection posters, A to Z, recently added
  or recently updated, with a search by name once there are more than fit
  on a screen. Selecting a poster opens its members.
- **Long lists load as they're scrolled**: a library's works, its
  collections and box sets, a collection's works, a playlist's entries, My
  List, recordings, History, Needs a match and Files with problems each
  load a page and the next as the end comes into view, with Show more for
  a keyboard or when it can't tell ([api.md](api.md#listings)). If the
  next page of a library fails, keep the loaded titles and show the error
  immediately above Show more. Only pressing it retries that page. When
  a library's pages overlap, the first occurrence of a title in the
  current page order supplies its position and details. Each poster in
  the grid gives its position among the distinct titles loaded so far
  and their count to screen readers. A new search or sort starts again
  from the top. Except in Needs a match and
  Files with problems, whose rows hold what's being typed, only the rows
  near the window are drawn; the list is as tall as what's loaded, so the scrollbar grows
  as pages come (the alphabet bar is for jumping ahead). On a TV, the
  remote's arrows reach a row before it's drawn. Back or Forward to a
  page returns to where it was scrolled, and the title focus was on,
  once what it had loaded is drawn again; going somewhere new starts at
  the top. A playlist or collection
  partly loaded is reordered as shown: a title dragged is placed after the
  one it now follows, and what isn't loaded keeps its place.
- **Filters**: watch status, genre and availability. The chosen ones are
  in the address, so a filtered view can be bookmarked.
- **Server-provided choices and more filters (planned)**, drawn from the server's browse
  description ([api.md](api.md#listings)): choices, ranges, toggles, text;
  and saved views per profile.
- **Alphabet bar** for title sorts, from the letters' counts; a date bar
  of years for date sorts. Follow the filtered listing and its direction.
  Ask for the counts with the first page of each load or refresh, including
  a jump or a scan's first page. Loading more titles in either direction
  keeps those counts. If the first page fails, ask separately for the bar.
  On desktop the alphabet stays fixed on the right and marks the current
  letter as the grid scrolls. On smaller screens and TV it sits above the
  grid, as the year bar does everywhere. Skip empty letters.
  Use the server's sort titles, folding accents and
  grouping numbers and other scripts under #. Choose a stop to focus the
  first matching poster. The bar stays in view there: earlier pages load
  when the viewer chooses Show earlier titles, without losing the focused
  title or the place on the page. Beside the desktop alphabet they also
  load on scrolling back up. A bar above the grid would move away from a
  viewer going back up to it, so there only the button loads them. See [Shelf and grid](../DESIGN.md#shelf-and-grid).
- **Sort** offers the [library orders](api.md#listings). Title and content
  rating start in ascending order, other values highest or newest first.
  Reverse sort order switches direction. Random has no direction button.
  Keep sort and direction in the address with the filters. A jump replaces
  the starting place without changing the address.
- Keep sorting visible. An expandable filter panel groups the filters,
  with year, resolution and dynamic range to come. Active filters remain
  visible and individually removable with the panel closed.
- Movie and collection posters use a 2:3 width-to-height ratio wherever they appear.
- **Badges** on posters: watched, in progress, a new episode, and where a
  copy is (another server's name) when it isn't local. A show the profile
  has started shows how many aired episodes here are left; one it has
  finished shows watched. Unavailable (every copy offline) shows to
  everyone; not matched (waiting in Needs a match) shows to
  administrators, who can match it, and to others such a work's details
  are on the way.
- **Posters** show the work's dominant color until the picture loads; a
  work without artwork yet shows the missing art: the empty collection's
  surface with the kind's icon, and no title on it.
- **Collections** and their pinned rows; a collection's
  page; smart collections show their rule to administrators, editable
  with a rule builder (conditions, _all_ and _any_ groups, the viewer's
  own data, sort and limit; [catalog.md](catalog.md#smart-rules)).
- **Playlists**: the profile's, made and ordered here, smart ones with the
  same builder.
- **A rule this version of the server can't read** is said on the page of
  its collection or playlist, in place of what it holds, with a way to give
  it a new one. The editor leaves the kept rule alone until then. If the
  server can read it again while the editor is open, the rule takes the
  notice's place, unless a new one was begun
  (DESIGN.md → Collections and playlists › States).
- **Box sets** ([catalog.md](catalog.md#box-sets), DESIGN.md → Box sets):
  a movie library's tab of the box sets with two of its films, each
  under the set's own poster from TMDB and "3 of 4 films"; a box set's
  page under the set's backdrop from TMDB, as a title page's, with its
  films in release order, the ones the server doesn't have as empty
  frames with their title and year, not playable,
  Play from the first the person hasn't watched; for administrators, an
  editor for its poster and whether it's shown. A profile with limits
  reads only the films it may watch, with no missing ones and no "of"
  ([catalog.md](catalog.md#who-sees-a-box-set)). Box sets aren't
  collections: never on Home or a library's home, never in "In
  collections".
- **People**: every name in a work's credits opens the person's page:
  their photo, name, what they're known for, birth and biography, then
  their works in the libraries the profile may see, newest first, each
  with their part ("as Neil", "Director"), and their jobs to filter by
  when more than one. From phase 7, their works outside the libraries
  follow in a Not here section, each with Request
  ([automation.md](automation.md#titles-that-arent-here)).

## A work's page

What it shows and in what order comes with the work from the server:

- **Labels** end the facts below the hero. Only administrators and main
  profiles see them. Only administrators can add or remove labels, with
  changes applied on Save. Respect the limits and access rules in
  [Accounts](accounts.md#limits). Show only this work's own labels.
- **Play** (or Resume, with the place); Play says where it plays while
  the cast button sends Play to a device ("Resume on Kitchen TV"), and
  its ▾ holds the other ways to play it: from the start, and just this
  time here or on a device from the cast list, without changing where
  Play goes ([Casting](#casting-and-remote-control)). TV layout gives From the start its own button and keeps ▾
  for a chosen remote destination or a download. While the title plays
  on a device, the page says so under Play, with Stop, and while that's
  the device Play goes to, Play pauses and continues it there rather
  than starting it again; for a
  show, the next episode, named by its number (Resume S5 E4) with its
  title and time left beneath. Once the profile is caught up, the button
  plays from the start (or resumes the first episode, named, where it was
  left part way the first time) and the line beneath says when the next episode
  arrives. Where this device keeps a download of what Play plays, Play
  plays it while Bosh can't be reached or away from home, and its ▾
  offers the other way
  ([Play and a download](#offline-downloads)).
- **Play next** and **Add to queue**, first in the page's More, while
  something plays where Play goes (this browser, or the device chosen in
  the cast menu), each saying where ("After Slow Horses here", "After 3 more on
  Kitchen TV"); a show's add its next episode. Done is said under the
  actions with Undo ("S5 E5 is in the queue on Kitchen TV."). With nothing
  playing there, they aren't offered: Play is the same thing then.
- **Details**: title, year, rating, runtime, genres, summary, cast and
  crew, the profile's rating (one star and its number among the actions,
  opening the five stars with halves: [catalog.md](catalog.md#peoples-data)), My List, mark
  watched or unwatched (with Undo; a film marked watched part way
  through keeps its place, so unmarking it brings Resume back). A
  person with several jobs is one credit (Director, Producer, Writer);
  an episode's guest stars are listed after its cast, by whom they play, or
  as Guest when that isn't known;
  the credits can be searched when there are more than 24. Each credit,
  and each name in "Directed by", "Written by", "Created by" and
  "Starring", opens the person's page.
- **Below the hero** ([DESIGN.md](../DESIGN.md#below-the-hero)): the
  details first, the tagline and bylines beside the facts: Released (a
  show's First aired, Status and Network), Studio, Country, Original
  title (when it isn't the title), Original language (when it isn't the
  library's), the TMDB score with its votes, Picture and sound, a film's
  Watch status once watched, and a show's Watched and In the library; each only when it has a value. Then
  the rows, each left out when empty: for a film Part of, Cast & crew,
  Extras, More like this, In collections and Where to watch; for a show
  Episodes, Cast & crew, Extras, More like this, In collections and
  Where to watch; then Copies and files for administrators.
  - **The facts line** in the hero is one piece shared by films and
    shows: year or years, runtime or seasons, age rating, up to two
    genres, then Watched or Following. The original title is in the
    details, not this line.
  - **Picture and sound** says, for everyone, what the library holds:
    each copy's resolution and HDR, best first, the languages of its
    audio (the original first, as [playback.md](playback.md#audio)
    finds it: the one its file marks, else the one in the work's original
    language; then the default,
    then by place in the file, the newest copy first) and audio
    description ("4K HDR, 1080p · French and English 5.1 · Audio
    description"), as the server sums them up: a film's from its copies (`formats` on `GET /works/{id}`), a show's from
    every copy of its episodes the profile may see (`formats` on
    `GET /shows/{id}`). How it plays says what will play here.
  - **Original language** is said against the language of the work's
    library, which its `library` reference carries.
  - **Cast & crew** is a row of the cast in billing order, then the
    directors, writers and creators, 20 at most, each person once (who
    acts in what they made shows their part), or with neither, the crew;
    each a face (or initials) with the name and the character or jobs,
    opening the person's page; left out when it has no cast and the
    bylines already name everyone See all would list (a film with only
    its director); **See all**, when it lists someone the row doesn't,
    opens the full list, searchable past 24,
    as a page of its own (`/works/{id}/cast`), which Back from a person
    returns to.
  - **More like this**: the provider's recommendations and similar
    titles that are in the libraries, then what's like it by the
    catalog's own score ([catalog.md](catalog.md#more-like-this)), that
    the profile may see, best first, at most 20, never a film of the box
    set Part of shows; none, and the row is left out.
- **How it plays**: one line under the actions says what will play
  here, the copy in plain words, the audio and the subtitles ("1080p ·
  English 5.1 · Subtitles off"; the audio's original mark is left to the
  menu), and opens one menu to change them:
  - **Copy**, when there are several, starting with "Best for each
    device", where the server chooses. Watchers see each copy in plain
    words (its resolution, its edition when they differ, and what it's
    like: "Best picture, in HDR", "Plays on every device");
    administrators also see HDR, audio, size and where it is (this
    server, the NAS, Alice's server). A copy that's offline is listed,
    can't be chosen, and says why ("Offline: its folder can't be
    reached"); for administrators the line says so too ("1080p (4K
    offline)"), since only they can bring it back. The choice is for this
    play; remembering it per work ([catalog.md](catalog.md#choosing-among-copies))
    is to come.
  - **Audio and subtitles**, chosen before playing. The subtitles are
    remembered per show or work, and the menu says so; the audio is for
    this play, until it's kept too ([playback.md](playback.md#tracks)).
- **Waiting for a match**: a work titled as its files' names say tells
  administrators it isn't matched yet, named from its file (or folder),
  with the way to Needs a match; to others its details are on the way.
  Of the administrators' ways to put a title right, its More and its
  card's Manage then hold only Choose the match and Scan its folder, not
  Edit details or Choose artwork. Choose the match is also there when Needs a match can't say:
  more wait than the newest 200 it's read from, or it can't be had.
  A show's facts give administrators its `folder`.
- **Seasons and episodes** for a show: seasons as their posters (tabs
  when a season has none), opening on the
  season of the next episode and kept in the address; episodes as rows
  with a still, number, title, runtime, air date and two lines of
  summary, marked watched or with their progress. Episodes still to air
  are listed with when they arrive and can't be played. An aired episode
  with no file here is listed in its place as not in the library, can't
  be played, and is marked only by its own toggle; a season only partly
  here says how many it lacks. Specials (season 0) are the last tab,
  after the show's seasons. Two episodes in one file with no chapters
  are one row ("1–2"), unless the person also sees a separate file of the
  second ([catalog.md](catalog.md#copies)); limits that hide one of the two
  hide the row ([catalog.md](catalog.md#access)). An episode has no page of its own: its title
  opens its row, with the whole summary (and its file, for
  administrators), and the show's address with the season and the
  episode (`/works/{show}/season-5/episode-4`) opens the page there.
  While something
  plays where Play goes, each aired episode's row has a More (⋯) with
  Play next and Add to queue. For administrators, More holds the show's
  episode order (aired, DVD, absolute) where it has more than one
  ([catalog.md](catalog.md#show-orders)).
- **Continue Watching** names an episode by its show, then its code and
  title ("S5 E4 · Missiles"). Movies and unfinished episodes show the
  time left and a progress bar when duration is known. Otherwise show
  "Resume" and keep the saved position. Without progress, show "Play"
  for a movie or "Next episode" for the next episode.
- **Where to watch**: the services it streams on in the person's country,
  with JustWatch named, where the administrator hasn't turned it off
  ([catalog.md](catalog.md#where-to-watch)); the page's last row, as
  words, not buttons.
- **Part of**: under the details, the box set the film is in, its films
  here in release order with this one marked, opening the box set's page
  (where the rest show as missing); one line alone when it's the only film
  of the set here.
- **Extras**, More like this, and the collections it's in (never its
  box set). What Extras holds (trailers among them or not) is still the
  owner's to decide; its row's place, after Cast & crew, is set.
- **For administrators**: fix the match (search providers, or enter an
  id), edit metadata (each field an override, with the source it replaced
  and a way back), choose artwork, split a copy off or merge works, set a
  copy's edition, and see each copy's files and how they probe (folded
  away at the foot of the page until opened).
  Fix the match lists the provider's candidates for the work's title and
  year, best first, each with its poster (served by Bosh), its score out
  of 100 and why (the title matches or differs, how many years off), the
  current match marked and
  not chosen again; below them, searching again with another title or
  year, and entering an id (TMDB's, or IMDb's looked up on TMDB). A work
  matched to one already in the libraries joins it, and the page goes
  there. Edit details and Choose artwork hold a draft and write nothing
  until Save (DESIGN.md#saving-in-a-dialog): Save is grayed out until
  something changes, sends every change in one request (`PATCH
/works/{id}/fields`, or `PATCH /works/{id}/artwork` for both kinds of
  picture), written all or none, and then the dialog closes, focus goes
  back to More and the change is said quietly ("Saved: Tenet's title and
  genres."). A show's date is called First aired, as on its page. Under a
  rating is the country it's for ("From TMDB, for the United States"), in
  the browser's own name for it, where it's known: one typed here is for
  the server's country (unless it's the rating there already, written another way), and the rating it replaced says its own where
  that's another. An empty
  title, or a value the server refuses, is said by its field and nothing
  is saved. Enter in a one-line field is Save (not
  while composing text); while it saves, the fields are read-only. A
  field's Use TMDB's only puts the value it
  replaced back in the form ("It goes back on Save."), with Keep mine to
  undo it. In Choose artwork the automatic choice gives the picture back
  to the server.
  Scan its folder scans the locations its files are in.

## Dialogs that edit

Every dialog that edits (Edit details, Choose artwork, a channel, a
provider, an XMLTV guide, renaming a group, a recording rule, a PIN, the
backups' passphrase, raising logging, setting a password, adding a
profile, making an account, a new app) writes nothing until its Save, and
is built on the shared `Dialog`'s `editor` (`web/src/ui/backOut.tsx`).
Backing out (Cancel, Escape, the close button, a click pressed and let go
outside it, a TV remote's Back, the browser's Back) closes it at once when
nothing changed, and otherwise asks **Discard changes?** in a small dialog
over it, with Keep editing focused; Keep
editing (or Escape or Back on the question) returns with focus where it
was. In a collection's Choose artwork, a picture on its way counts as a
change. A link in it asks the same way, and Discard then follows it. Edit
labels is the exception: backing out drops what was ticked, unasked.
Escape is caught on keydown, so a second Escape can't close it without
asking; a held Escape, or one that ends composing text, is ignored. While
it saves it can't be closed. Closing or reloading the tab while one has
changes asks as the browser does. A dialog that keeps its values in its
controls is changed when a control the person used differs from its
value when it showed.

While one has changes, or is being saved, Autoplay's next title, Play from
another device and the system's Next (its media keys, or the lock screen's
button) play in the small player, and the dialog stays as it is
(`web/src/player/unpressed.ts`). A recording rule opened over Live TV's
player stays too, over whatever another device plays there
(`web/src/player/over.tsx`). With nothing changed, what plays opens over the
window and the dialog goes with its page.

Its foot stays in view as it scrolls, and on a TV its title too, as in every
dialog. Save (`DialogSave`) is off, still
focusable, until something changes, except where the dialog opens with
something to save already: a password made up for someone, a new recording,
raising logging, a playlist with no connection limit set yet (Save sets the
one shown). It waits while what a dialog starts from loads. A number counts
as it's typed. A recording rule being stopped can't be saved, nor one being
saved stopped. Refused, by the form's own check or by the server, focus
goes to the first field in error, but stays with someone who moved to another
field while the server was asked.

Every dialog's buttons are one piece, `DialogFoot` (`web/src/ui/DialogFoot.tsx`):
Cancel first and quiet, then the action
([DESIGN.md](../DESIGN.md#a-dialogs-buttons)). A recording rule's foot is its
own, in the same order. A provider's dialog sends only the limits that were
changed, so another administrator's change made meanwhile stays.

"Stop recording?" over Live TV's player, or a cast's remote, stays until it's
answered: through the end of the program, a change of channel and whatever
another device plays there
(`web/src/live/recordings/StopQuestion.tsx`). If the recording ends
meanwhile, it says so and has only Close, as it does when the server answers
that it has ended (`recording_ended`). Recordings asks the same question,
which stays as its row leaves Coming up. Stop recording reads the schedule
first, so one that ended a while ago, unheard of here, isn't asked about. A
one-off's rule goes with its recording in that one request.

Any dialog, editing or not, gives focus back to what opened it as it
closes, unless the page has put focus somewhere itself
(`web/src/ui/modal.ts`). Where that's gone from a player (Record goes
between programs), focus goes to Play, or to the cast button on a device's
remote, which has no Play. A card over either has it on its first action.

### Leaving the collection editor

The collection and playlist editors are pages, so with changes not saved
they ask **Leave without saving?** before they're left
(`web/src/collections/leaving.tsx`; the words are in
[the design guide](../DESIGN.md#collections-and-playlists)):

- What asks: a link elsewhere, the browser's Back, the top bar's search and
  bell, opening the small player, the system's Next for a small film, a small
  channel sent to a device from the cast menu, switching profile and Sign out.
  Cancel and the way back don't. Closing or reloading the tab asks as the browser does.
- What nobody here pressed doesn't ask: Autoplay's next title, and Play from
  another device, start in the small player and the editor stays as it is
  (`web/src/player/unpressed.ts`). A channel that stops in the small player, here
  or on a device, waits there with a sign rather than opening to say why. Opening that player asks. Under a dialog
  with changes of its own, the system's Next doesn't ask either. If it was asked
  before Autoplay moved on, Leave opens what plays now.
- Leave does what was asked for; Back goes where it would have, however
  many pages back that is. In a tab that began at the editor it takes the
  editor's own way back. Staying keeps the changes and gives focus back.
- Switching profile asks once, before a PIN, with the user menu still open
  under the question. What one profile typed is never there for the next.
  A switch made in another tab can't ask: it drops it, and
  [says so](#two-tabs-one-session).
- A switch made here as the editor is saving waits for all of it, a new
  picture too, and isn't made if the save fails, or hasn't ended in 10
  seconds: the switcher and the editor say why.

### Back with a dialog open

The browser's Back, the phone's swipe and its Back button do what Escape
does to any dialog: they close the last one opened, asking first where
Escape would, and the page stays (`web/src/shell/dialogHistory.ts`).

- While a dialog is open, the tab's history has one more entry for the same
  page, however many dialogs are open over each other. Back takes it off;
  while a dialog is still open it's stepped onto again.
- Closed any other way, the entry is stepped off, so the next Back goes
  where it would have. Forward onto it opens nothing, and steps off again.
  A page gone to from the dialog takes its place.
- Opening a dialog drops the pages Forward had, as going to a page does:
  browsers have no way to add an entry and keep them.
- Loading the page again with a dialog open shows the page without it.
- An editor with changes not saved has the entry too, so Back can ask
  ([Leaving the collection editor](#leaving-the-collection-editor)). A
  dialog open over it is closed first.
- The router isn't told of the entry: `routerWindow` gives it the history
  without one.
- A dialog its page's address opens (`addressed`: what a move did) has an
  entry of its own already, and Back leaves it as it does any page.
- Menus and the player's panels aren't dialogs here: the browser's Back
  leaves the page, and a remote's closes them.

## A person's page

- **Who they are**: their photo (or their initials), name, what they're
  known for (their departments, most titles first), when and where they
  were born, and their biography clamped to three lines, with More when
  it's longer. What the provider says of them is fetched the first time
  the page is opened; the page shows what's known without it.
- **In your libraries**: their works the profile can see, newest first,
  as posters with the year and their part ("as Neil", "Director,
  Writer"). An episode they were a guest star in is there too ("as Ines",
  or Guest when their character isn't known), names its show, season and
  number ("Harbor Lights · S1 E3"), and opens its row on its show's page. A choice of the jobs that narrow the list (Acting, Directing,
  Writing, Producing, Music) with how many titles each, kept in the
  address (`/people/{id}/acting`); a job in every title names the first
  choice instead of All.
- **Back** to where they were opened from (the work, or the search), or
  to Search when opened by its address.
- Someone with no works the profile can see is "Nobody by that name
  here".

## Search

- Films, shows, people, collections, box sets and playlists opened from
  results link back to Search results, keeping the query, filter, scroll
  position and focus on the result. Leaving Search clears the visible
  query without removing it from history. Playing the selected work and leaving
  playback keeps that return path. On TV the initial Play or Resume
  action stays visible even when the title wraps.
- Typing from another page adds one history entry. Further edits replace it.
  Older results or address changes from typing never overwrite newer input.
  Back and Forward restore the query in the address.
- After a quarter-second pause the client asks for matches and the first
  page of matching collections in each library. It groups up to eight
  libraries per request. Each page keeps its own place in library order,
  cache entry and retry. Typing again cancels pending searches for the
  old words when no one else needs them. Playlists are shared between
  searches and filtered by name in the client.
- As the person types, results grouped by kind (titles, then channels and
  programs, then people, collections and box sets), best match first
  ([catalog.md](catalog.md#search)).
- Enter opens a full results page with filters by kind and library: the
  kinds found, with their counts, in the address.
- Recent searches per profile, each removable and all clearable: with
  nothing typed, the search page shows them, then the libraries to browse.
  A search is kept when it's sent or one of its results is opened.
  Clearing all offers Undo. On TV start on the first recent search if present.
- People are matched from the start of any word of their name, and
  ordered by how many titles of theirs are in the libraries; the best
  match's works follow, so searching a name finds what they made.
- **Search everywhere** (phase 7, once a library takes requests through a
  Radarr or Sonarr connection, for a profile that sees titles that aren't here and may request, while TMDB is connected): an
  action below the results looks beyond the libraries, and leads the page
  when nothing here matches. Only then does the query go to TMDB; titles
  that aren't here follow the libraries' results under Not here, each with
  Request
  ([automation.md](automation.md#titles-that-arent-here)).

## The player

The player plays what the server decides ([playback.md](playback.md)); it
reports what it sees and does what the server answers.

- **Starting**: the player for a title or live channel opens as soon as its
  code and words arrive, even if the loading message just appeared. Closing
  it before then starts no session. For a title it builds the browser's device profile
  ([playback.md](playback.md#device-profiles)) from
  `MediaCapabilities.decodingInfo` and `MediaSource.isTypeSupported`,
  corrected by the web client's list of what each browser claims and fails,
  sends it with the play request, and plays the decision's address: direct
  in `<video>`, or HLS. Safari, which plays HLS itself, says it takes
  QuickTime files (asked of `<video>`) and 5.1 sound, which it mixes down.
  For HLS with one rendition played through hls.js, the player asks the
  browser to preload the decision's master playlist while the library
  loads. With several renditions hls.js makes every request. Canceling the
  opening removes the hint and stops the session, even if the browser
  has already fetched the playlist.
- **Seeking back in a stream**: when the new place isn't buffered and
  hls.js is still downloading a later segment, the player starts loading
  at the new place without waiting for that segment. It keeps the video
  already buffered. On a remux it also fills a gap before finishing a
  later download if the video from the new place to the gap lasts less
  than the segment being downloaded. With several renditions it leaves the download and
  the choice of rendition to hls.js. Native playback handles its own seeks.
- **Resuming a direct file**: the player keeps the opening frames out of
  view while the browser seeks to the saved place. For a movie in several
  files this is the place within the part it opens. A seek made before
  the file loads takes precedence. Later seeks in the same file keep the
  picture on screen.
- **Read ahead**: a work's page has the start of what its Play plays read
  ahead as it opens, and again as Play or From the start is pointed at or
  focused ([playback.md](playback.md#reading-ahead)).
- **Opened with no answer**: opened at its address, with nothing chosen, the
  player first asks where the title got to. With no connection, or no answer,
  a download of it kept here plays instead ([Offline downloads](#offline-downloads)).
  With none, the failure card says the server can't be reached. Try again asks
  again, and nothing plays by itself once there's a connection.
- **Until the first picture**: a stream (converted or not) shows the
  Starting card until its first picture comes, saying the video is being
  converted, or got ready, for this browser. Only pausing does anything
  meanwhile: the card covers the controls, so it has a Pause of its own, which
  takes the focus from what it covers. A file played as it is shows the browser's own wait.
- **Sound refused**: a browser that won't start the video with sound (the
  press that asked to play long past, as Safari counts it, after a slow
  answer) has it start muted, and says so, with Unmute in the controls;
  so does a stream taking over from another. One the queue plays on its
  own (the next episode) waits for a press instead: nobody may be there to
  turn the sound on.
- **A failing decoder** at start (a codec the profile claimed but the
  browser can't play) is reported, and the player asks again; the server
  avoids it from then on ([playback.md](playback.md#device-profiles)).
  Safari says a codec it won't play the same way as a source that didn't
  load; what failed, asked for again with `HEAD` requests (5 s at most,
  and given up when the player closes), tells them apart: one that
  answers counts against the codec. For a file played as it is, that's
  the file; for a stream that sends a codec besides H.264 and AAC, copied
  or converted, what Safari loaded of its first rendition: its init
  section, its first segment, those from where it starts as far as it had
  read, and the one after. That holds for a stream never sought that
  hasn't played, or, in one size, has played less than 5 s (the picture
  first, then the sound refused). Later the segment that failed may be one
  let go since, or another rendition's, so there it doesn't count.
- **The code that plays a stream** (hls.js, and mpegts.js for Live TV) is
  fetched as it's first needed. Where it doesn't come, the failure card says
  whether the server can't be reached or that part of the player couldn't
  load, as after an update of the server, which reloading the page mends.
  Try again fetches it again and plays from the same place. It isn't tried
  again by itself, as a stream that fails is.
- **A copy that can't play here**, with nothing to convert it (the server
  converts no video, or the profile isn't converted): the player says
  what the copy is and why, offers another copy that plays here as it
  is, or Play on… (the work's page, with its Play button's ▾ open), and
  names who can change it. An administrator gets a link to the setting:
  Settings → Playback, or the profile's limits in Settings → Users.
- **A browser that plays no stream** says why in two sentences, here and in
  Live TV (before a channel takes a connection): its Media Source Extensions
  are turned off or missing, which a page can't tell apart, or they take none
  of the formats Bosh streams in. What plays as it is still plays.
- **Controls**: play and pause, seek with previews from the sprite sheets,
  ±10 s, chapters, volume, full screen, picture-in-picture, playback speed
  (for videos too), next and previous in a show or playlist, and **the cast
  button**, which moves what plays to another device
  ([below](#casting-and-remote-control)).
- **Resuming**: a work's page and its cards offer Resume (with the
  place) or Play from the start; the player asks "Resume from 1:02:14"
  or "Start over" only when it opens without that choice (a bookmarked
  address, the system's media controls).
- **Skip intro** and **Next episode** at the markers. Skip intro shows
  by itself for its first 8 seconds as the playhead enters an intro, even
  with the controls hidden, then only with the controls, fading out with
  them over the same 250 ms (kept in the page for a screen reader's
  browse mode, but out of Tab's way), or while the mouse is over it or it
  has the focus. The 8 seconds count only while it can be seen: a card
  over the picture, the small player, picture in picture, a hidden tab or
  a stream asked for again keeps the time left. Entering the intro again, by a seek from
  outside it or by playing up to it again, gives a fresh 8 seconds; a
  seek inside it doesn't, nor a new stream of the same title (another
  quality or track, or one asked again after a failure). The window
  losing the focus leaves a focused pill shown. On a TV it takes the
  focus only in those 8 seconds, and gives it back to Play as they end;
  after them, Up from Play goes to the seek bar and Up again to Skip
  intro, shown with the controls. S skips it too, shown or not.
  Up Next at the
  credits, counting down 10 seconds, with the choice to stay: what's next
  in the queue, and where it comes from ("In your queue", "Next in Slow
  Horses"). With autoplay off, the same card without the count, waiting;
  after three titles in a row played on their own, "Still watching?"
  ([playback.md](playback.md#the-queue)).
- **The queue** (built with phase 1b2; [playback.md](playback.md#the-queue)):
  a Queue button in the control bar, with Up next's count on it, opens a
  panel beside the picture: what plays now; **Up next**, the titles added
  by hand and those of a list shuffled, each with its still, title and who
  added it from another device, Play now, a drag handle with Move up and
  Move down beside it, and Remove (with Undo); **Clear** and **Shuffle** at Up next's head;
  then **Next in Slow Horses** (or the playlist's or collection's name),
  the source's next three, which play in order and can't be moved; and at
  its foot the profile's **Autoplay** switch. Empty, it says nothing's
  next and how to add something (Add to queue, in a title's More). Q
  opens and closes it. Changes from another device show at once, and a
  title removed elsewhere is said once ("Removed on Kitchen TV"). A
  Jellyfin app's own queue is shown without Move, Remove or Clear.
- **Ad breaks** (under consideration): "Skip ad break" at each marked break of a recording, or
  skipped without asking where the profile chose that; administrators can
  move, add or remove a break from here
  ([playback.md](playback.md#ad-breaks)).
- **Tracks**: audio and subtitles from the menu, each named by its
  language, then its title where that isn't the language's name in any
  case ("ENGLİSH" is English, [catalog.md](catalog.md#names-alike)), then
  the marks its title doesn't already say: audio description,
  commentary, hearing impaired (SDH, for subtitles), original (the
  file's mark, else the work's original language, as
  [playback.md](playback.md#audio) finds it)
  ("English 5.1 · Audio description"; [scanning.md](scanning.md#reading-a-file)). The server
  reads the titles and names those marks, in order, in each track's
  `label_marks`, so a client holds no title rules of its own; How it
  plays names them alike, and its playback line leaves out Original; a
  track the player switches itself in direct play switches at once, else a
  new stream is asked for and switched to on the old one's last picture.
- **Subtitles**: text drawn by the player (WebVTT, with styling where the
  track has it and the person's size, color and background), picture
  subtitles drawn beside the stream as Pley's do
  ([playback.md](playback.md#subtitles)), or burned in when the server
  must; timing moved from the menu. While the controls show, text stays
  above them however many cues show at once
  ([DESIGN.md](../DESIGN.md#the-players-controls)). A cue its file places shows
  where the file says ([playback.md](playback.md#subtitles)). Cues the file gives
  the same start and end all show, the first lowest, up to 50. One it
  repeats shows once, and the shapes an ASS script draws with, and its
  notes (`{a note}`), aren't shown as text. From phase 1e the menu's "Find
  subtitles…" searches the subtitle providers and plays the one chosen
  ([playback.md](playback.md#subtitles)).
- **Quality**: the server's menu ([playback.md](playback.md#quality)),
  Original and Automatic first. While Automatic plays, its label says what
  plays ("Automatic · 8 Mbps 1080p").
- **Reports** every 10 s while playing and on each change, with what the
  player measures for Automatic: buffer, waits, delivery, download speed,
  dropped frames ([playback.md](playback.md#automatic)). A step down
  prepares the new stream while the old plays and switches on its last
  picture, saying once "Quality lowered to 8 Mbps 1080p".
- **Details** (How it plays, a panel from the menu or the badge): how it
  plays and why (the server's reasons), what goes in and out, the copy
  and where it comes from ("From Alice's server, through her relay"), and
  Automatic's last step and why. In says the copy's picture and audio
  track, or of a copy of several parts those of the part playing. Out
  says what a stream sends ([playback.md](playback.md#streams)): "Copied", or for converted video
  its codec, size and bitrate ("H.264 · 1080p · 11.8 Mbps", "· HDR to
  SDR" when tone mapped), for converted audio its codec and channels
  ("AAC · 5.1", "E-AC-3 · 5.1"), the subtitles drawn in or WebVTT beside
  the stream, and the container ("HLS, fMP4 segments"); "Direct Play" for a
  file played as it is. Playing names the quality; where the video is converted
  to one, its bitrate is the video's and the sound's together, so it says so
  ("4 Mbps 720p, sound included", beside Out's 3.8 Mbps for the video alone).
  A reason a newer server gives and this page has no words for is said to be
  one. The last step is the step down or up during this
  title ("Down to 4 Mbps 720p at 12:04, for the connection."); or, where
  Automatic started below the Original from the network's memory away
  from home, "Started at 12 Mbps 1080p, what this network carried last
  time"; or "None yet".
- **The badge** in the control bar, before audio and subtitles: how it
  plays in a few words, opening How it plays. "Direct Play" (the file as it
  is), "Direct Stream" (video and audio copied into HLS), "Streamed · Audio
  converted", "Video Transcoding", "Video and Audio Transcoding". Each new
  stream (a step of Automatic, a quality or track changed) says its own.
  On phones, Settings shows the streaming status beside How it plays
  and the control bar leaves it out.
- **Picture in picture**: subtitles are sized from the picture-in-picture
  window's height while it's open (the person's size as a share of it:
  5.5 % for Medium, at least 12 px), the one showing too, following it as
  it's resized, and go back to the player's sizes when it closes. The TV
  layout's zoom doesn't change their size there.
- **Keyboard**: space or K pause, J and L ±10 s, arrows seek 5 s and
  change volume 5 %, Page Up and Page Down seek a minute on the bar,
  F full screen, M mute, C subtitles, Q the queue, S skips the intro
  (while one plays, shown or not), N next, Shift+N previous, < and >
  speed, numbers jump to a tenth of the way; listed with `?`.
- **Media keys and the system's media controls** (the Media Session API):
  title, artwork, play, pause, seek, next.
- **Leaving** the player keeps playing in a small player in a corner while
  browsing, until closed. Its Play is there from the start, and
  `aria-disabled` until the server answers with something to play. All four corners are available to keep focus
  and restored cards visible. Back returns to the page that opened playback,
  restoring the initiating card and shelf position when available.
  When Continue Watching advances to another episode, focus returns to
  the same show's card.
  Another Back continues through the browsing history. Queue advances
  share one player history entry.

## Music

With the music phase ([PLAN.md](../PLAN.md#phases)):

- Artists, albums, tracks; an album's page with its tracks and discs.
- **A bar at the bottom** that plays while browsing: the track, controls,
  the queue (the server's, so it follows to a cast or another device),
  shuffle, repeat.
- Gapless across tracks ([playback.md](playback.md#music)).
- **Audiobooks**: a book's page with chapters and progress; speed, sleep
  timer and bookmarks in the player; resuming at the chapter on any
  device.

## Live TV

- **The guide**: channels down, time across, now in the middle; a
  channel's logo, number and name; programs with their titles and
  progress; jumping by day and to now; filters by group and favorites
  ([live.md](live.md#the-guide)).
  - Favorites, then Recently watched (the last few channels the profile
    watched), lead the guide as sections above the groups; a star on a
    channel adds it to Favorites. Both are the profile's.
  - Today opens at the half hour at least 30 minutes before now; another
    day at 6 PM. A program begun before the left edge keeps its title in
    view.
  - The days are the device's. When its time zone changes with the guide
    open, Today is today there, at the same time and with focus on the same
    program; a day chosen keeps its date and the hour of the day it was at,
    as does Today when it hasn't got that time. Midnight passing while the
    guide is looked at changes only the day's name: Today becomes the day
    before, by its weekday, with its rows, place and focus as they were, and
    Next day or Now goes to the new day; a day chosen keeps its date.
  - Coming back to a guide left open overnight turns it to the new day, at
    now, with focus in a row on what's on there: when the browser shows the
    page again (its tab, its window, a screen woken) or the guide is opened
    from the channels. A screensaver the browser doesn't tell the page of
    changes nothing. A day chosen stays, where it was, until it's past.
    Anything open over the guide, such as a program's details, stays open.
  - A program matched to a work shows the work's picture where the cell
    is wide enough; a program a rule will record has the recording mark
    (a red dot, [DESIGN.md](../DESIGN.md#live-tv)); New and Live as tags.
  - A channel with no guide shows "No guide" across its row and still
    plays; where a guide runs out, its rows say so from there on.
  - The keyboard: the guide is one stop in the tab order; the arrows move
    by program and channel. A channel's star is between it and its
    programs (a phone draws none), and Up and Down on one go along the
    stars. Up and Down keep the selected time. Home and
    End move to the ends of the row. Enter opens a program. A TV remote
    moves the same way. Focus put elsewhere while a move waits for its
    row to load stays there. On TV, entering today's grid starts on what is
    airing now. Re-entering preserves a deliberate choice until Now is
    selected. On TV a line above the grid has the full title and time of
    the focused program, or the name and number of a channel focused by its
    cell or star. While focus is elsewhere it has where focus would go.
  - Choosing a program opens its detail; choosing a channel watches it.
- **Many groups** ([live.md](live.md#a-large-lineup)). A row of group
  pills holds a dozen groups. A lineup with more has **Groups** instead,
  first in the row, beside the profile's own channels.
  - **Groups** is a picker. It has a search across groups and regions,
    whatever their case ([catalog.md](catalog.md#names-alike):
    "türkiye" finds "TÜRKİYE", "IŞIK" finds "Işıklar"), then:
    - Your channels, Favorites and Every channel, by number;
    - the profile's pinned groups;
    - groups with no region;
    - each region, closed, with its groups and channel counts drawn when
      it opens.

    Choosing a group shows it, as a pill while it's chosen. A pin keeps a
    group in the row, up to 8.

  - **Your channels** is where the guide and Channels open. It's the
    profile's Favorites, Recently watched and pinned groups, or its
    administrators' Start here groups until it pins one.
  - **A first look**: a profile with no favorites, nothing watched and
    nothing pinned sees what to do first, above the Start here groups:
    - how many channels there are;
    - Browse groups, and, on the guide, that a channel's number can be
      typed. The channel grid leaves that out: a number isn't typed there
      yet, and the line says it again once it is;
    - the channels watched most in the home this week.
  - **Long lists draw what's in view.** A guide view of more than 120
    channels draws the rows on screen and a few either side, in a scroll
    of the whole list's height. It asks the server for each window
    ([live.md](live.md#a-large-lineup)). The keyboard moves on through
    rows not yet drawn, and keeps its one tab stop.
  - **A number typed** on the guide (or a remote's number keys) shows
    "Channel 104" and goes to that channel when typing stops, or at Enter.
    The channel is shown in the view on screen if it's there, else in
    Every channel. Find a channel takes numbers too, the exact one first.
- **A program's detail**: its picture, time and channel; what it is from
  the guide; Watch (while on), Record and Record series (where the profile
  records), a link to its work when matched, and its other airings.
- **Channels** as a grid with what's on now, for zapping, in the same
  sections as the guide, each channel once. Where it shows several
  sections (Your channels, or every group of a small lineup), each shows
  a dozen and "See all 312 in Sport". One section alone (a group,
  Favorites, what Find found) shows 60 at a time, with "Showing 60 of
  412" and Show 60 more, or says why it has none.
- **Watching** a channel: the live player with the pause buffer (pause,
  rewind within it, back to live; [live.md](live.md#pausing-and-rewinding)),
  channel up and down, and the guide over the picture.
  - Behind live, the bar says how far ("1:24 behind") with **Back to
    live**; at live, a quiet Live mark. Seeking forward stops at live.
  - **Try again**, on a channel that failed, opens a new session, which
    plays from live even if the last one was paused or behind. It starts as
    the first did, with the spinner until the picture comes. It shows neither
    the last one's picture nor its notice of a switch of feeds.
  - The guide over the picture is a band at the foot: the sections'
    channels with now (and its progress) and next; The whole guide leaves
    the player for the guide page.
  - **Record**, from the player, the program or the series, as in a
    program's detail; a program already begun records from now, since
    what aired is in the buffer only.
  - A feed failing over says "Switching to another feed…" over the last
    picture, then a short notice of the feed it moved to; a channel whose
    every feed is offline says so, with Choose another channel.
  - Keys, beside the player's own: Page Up and Page Down change channel,
    E goes back to live, G opens the guide, R record; the arrows seek
    within the buffer.
  - **Leaving** the player while it plays shrinks it to the small player,
    as a film's does: in a corner, above the bottom bar on phones. It
    keeps the pause buffer and the place behind live. It shows the
    program, the channel and its state: Live (a dot), or "1:24 behind"
    with Back to live beside it. It has play and pause, Open the player,
    and Stop.
    - **Stop** (the small player's close, or the full player's) ends the
      channel at once and frees its connection
      ([live.md](live.md#connections)).
    - A film or an episode starting stops the channel: one thing plays
      at a time. Opening a channel stops a film's small player.
    - A player showing a card (no connection free, offline, taken over)
      has nothing playing, so leaving it stops it. One that arrives in the
      small player opens it, to say why; over a page or a dialog with changes
      not saved it waits there, "Not playing" in place of the channel's state,
      until it's opened.
  - **Reports** to the server every 10 s keep the session, from a
    worker's timer, so a tab in the background (whose own timers the
    browser holds to once a minute) doesn't lose it; where a worker can't
    run or its script doesn't load, the page's own timer. Each says
    whether it plays in the small player, for "No connection free".
  - **A channel's address** with neither `?on=` nor `?here`, on a page
    just loaded, waits up to 5 s for the account's devices to be listed,
    so it plays where Play goes ([casting.md](casting.md#live-tv)); after
    that first wait, a channel opened plays where the list says then.
- **A channel played as it comes**: where the decision is the feed as the
  provider sends it, one MPEG-TS stream, the browser plays it through
  mpegts.js, with these rules from Pley's live player:
  - **A cushion**: the player starts playing once 2 s are buffered, and
    after a stall waits until 4 s are, so the gaps between a provider's
    bursts play through. Before it first plays, it counts from the start
    of what's buffered, since a stream's first picture often comes a
    moment after 0. It checks for the first two seconds of data every
    50 ms. After a stall it checks every 250 ms at a playback rate of 0, which
    fires no `pause` (so the wait isn't taken for the person pausing) and
    which mpegts.js's live catch-up leaves alone. Either wait gives up
    after 6 s, for a channel sent slower than it plays. The spinner stays
    up while it waits.
  - **A stream that starts over**: the server moves the times of a stream
    whose clock starts again ([live.md](live.md#as-built-tuning)), but not a
    step back of less than 10 s. Where the timestamps do go back,
    mpegts.js can freeze for good: it drops audio behind what it has,
    and the new pictures land over what already played. When the picture
    hasn't moved and nothing more is buffered for 8 s while the stream
    keeps coming (bytes for at least 5 of those seconds, the last within
    1.5 s), the player opens a new mpegts.js player on the same stream,
    in the same session, and the server starts it at the pause buffer's
    last keyframe. It reports to the server first, which marks the
    session seen across the gap between the two readers
    ([live.md](live.md#connections)); a session that has ended (`gone`)
    stops with the server's reason instead of being tuned again. A
    player that has never moved (moving means the picture moving on two
    looks in a row, so mpegts.js's seek as it starts doesn't count), or
    that freezes again within 2 minutes, plays the transcoder's HLS
    instead, which takes the jump, as one that errors does. A tab in the
    background that hasn't played yet isn't judged, since the browser may
    not load its video until it's shown.
  - **Muting and media errors**: only a refused autoplay
    (`NotAllowedError`) mutes the channel, never a `play()` cut short as
    the player lets a stream go (`AbortError`); after hls.js recovers from
    a media error, the player calls `play()` again (unless it's paused),
    since the recovery leaves the video paused without a `pause` event.
  - **A picture it can't decode**: a buffer error that comes back after
    hls.js's recovery (`bufferAppendError` on 4K H.264 some browsers
    can't decode), a playlist whose codecs the browser can't take, or,
    in the browser's own HLS, a decode error or a source it doesn't take
    (one before anything played only once the playlist, asked again,
    loads: Safari says a playlist that didn't load the same way),
    asks the server for a smaller picture, once a session
    ([live.md](live.md#tuning)), asked once more if unheard, showing only
    the spinner meanwhile; given one, the player reads the same playlist
    again from live, paused if it was. Refused again, or with nothing
    smaller, it fails as any error does; a session that ended meanwhile
    says why.
  - **A quiet provider** isn't touched: when nothing comes, the cushion
    waits for it.
- **No free connection**: a dialog listing the connections in use (who
  and what, as far as the person may see), with **Take over** where the
  rules allow ([live.md](live.md#connections)); a viewer taken over or
  taken back sees why. Focus starts on Choose another channel, never on
  Take over. A small player's connection is listed like any other, with
  "in a small player" after its device, and can be taken over; one whose
  channel is still starting, with "starting the channel". Someone whose
  start is taken over sees who took it, as someone watching does.
- **Watching together**: with a saved group or one-time selection in
  Casting, Watch starts [one live session](playback.md#live-tv-groups).
  The live player shows the group and timing beside the channel. Pause,
  seek, change channel or return to live for everyone. Volume stays local.
  In Casting, Now playing has the same channel and time controls and
  Devices changes membership and browser sound. Channel steps wrap at
  either end. The small player names the group. Stop ends playback on
  every member. Keep the player open until the server sends Stop.
  Leaving during startup cancels that request even if the session
  arrives later. A second Watch can reuse a confirmed group. An older
  channel's late plan must not take over the new address.
  Announce shared controls after the server accepts them
  and show a refusal in the player. A refused selection
  never sends separate plays. An explicit Watch here stays local.
  If the stream ends or a browser can no longer play it, that browser
  shows that the channel stopped and offers **The guide**. It never
  tunes the channel on its own. Channel keys do nothing on this card
  and G opens the full guide.
  Keep channels out of a movie's Join menu.
- **Casting a channel** ([casting.md](casting.md#live-tv)): Watch goes
  where Play goes, with a ▾ for just this time (or plays here, and says so
  once, where Play goes to a player that takes no channel), and the live player has a
  cast button that moves the channel to a device. While it plays there,
  the player is that device's remote: channel up and down, Stop, volume
  where the device has it, the guide and Record, and one line saying the
  device has no pause or rewind, with Watch here. The cast menu lists the
  channel under Now playing with channel up and down and Stop. A cast
  refused for no free connection shows the player's card for that
  device, whose Take over takes the connection and casts again; a cast
  that stops says why. While the devices aren't listed (the remote socket
  never connected, or was lost), the remote stays, and closes once the
  live session it plays as, asked for every 5 seconds, has ended; listed, it
  closes when its device is gone or plays no channel of the profile's. It
  knows the session from the cast's answer or the devices' list. Stop closes
  the remote once the server has it, also while the channel starts or the
  device changes channel, which it gives up; Watch here plays the channel
  here only then. When the server can't be reached within 10 seconds, or
  refuses, the remote stays and says why, a small one opening to say it. So
  does a remote whose device refused a change of channel. Over a page or a
  dialog with changes not saved, a small one says it in its bar until it's
  opened.
  While the channel moves from another device, both stop it there first,
  and stay if they can't. Pressed before the devices are listed, when the
  remote has cast nothing, Stop closes it, and Watch here waits for them
  (5 seconds at most): it stops the device unless something else plays
  there, and where it can't, the remote stays, says why and goes on as if
  it hadn't been pressed.
  Show channel casting controls when the server lists a reachable Google
  Cast or AirPlay device, including in TV layout.
- **Recording**: from a program, record this or the series, with padding
  and how many to keep; the recordings list; rules, their conflicts by
  priority, and what's coming; recorded programs play from their work's
  page like any copy.
  - **Recordings** is a Live TV tab, shown only to a profile that records,
    with Coming up (by day, conflicts first), Recorded (what ended in the
    last 30 days, recorded, missed or failed, with Delete) and Rules. The
    event stream's `recording_changed` and `schedule_changed` keep it, the
    guide's marks and Record up to date.
  - A member sees their own profile's recordings and rules; another's
    shows only as "another recording" when it is a conflict's reason.
    Administrators see everyone's, with whose they are, named from the
    recordings' own answers: the guide, Recordings and the player's Record
    never read the accounts, so they never ask for administration's
    password.
  - Each conflict starts collapsed, with the time connections run out,
    the competing recordings and the connection limit when known. Show the
    channel count too when recordings share channels. The scheduler has
    already tried eligible alternatives. The rule owner or administrator
    can check the effect of a priority change before confirming it. Show
    lost recordings, respecting profile privacy, and warn if the preview
    is unavailable. Administrators can change provider settings and members
    can ask them for another connection. Missing feeds have no capacity fixes.
  - A series rule skips episodes already in the library; a new-only rule
    takes the guide's New mark.
  - Coming up's Don't record, Skip this one and Stop say so at its top
    with Undo: a one-off's rule, which the stop's answer has, is made
    again; a series' airing is put
    back (`POST /live/recordings/{id}/restore`), and a stopped one records
    the rest. Undo waits a few seconds for a stop to finish. When what it
    put back will be missed, it says so, as a caution.
  - The recordings folder's field is empty while the folder is the
    default (`recordings_folder_set`), so saving it unchanged keeps the
    default rather than pinning its path.
  - A show's page marks its episodes recording now or to record, with a
    link to Recordings; a recorded copy is a copy like any other, in the
    copies picker and Copies and files, named by its channel and day.
- **Administrators**: providers, feeds merged into channels (and split),
  guide sources, connection limits and the reserve, in Settings → Live TV
  ([DESIGN.md](../DESIGN.md#settings--live-tv)): Providers (each with
  Test, health, its connections in use, limit, the reserve and order;
  adding Xtream, M3U, or an HDHomeRun found on the network), Guides
  (XMLTV by address or file, the providers' own, Schedules Direct's
  sign-in, lineups and station matching, the days kept ahead), Channels
  (the lineup: filters, merge, split, keep apart, a channel's own edit,
  feeds without a guide) and Groups (rename, merge, hide, reorder, A to Z
  per provider), with the pause buffer and the recordings folder.
  - A large provider ([live.md](live.md#a-large-lineup)) adds a step
    after Test: choose the regions and groups to bring in, starting from
    the server's country, never everything. Later, its card has Choose
    groups, and new groups arrive hidden.
  - Channels come a page at a time (50), with filters by region (or No
    region: the groups without one, and channels with no group), group,
    state and provider, counts for the whole filter, Choose all matching
    for Hide and Show, and Merge of 2 to 10.
  - Groups come by region, with Show all and Hide all a region, and
    Start here (up to 8) for profiles with no pins.
  - Channels in Jellyfin apps: every shown channel, or only each
    profile's Favorites and pinned groups
    ([jellyfin.md](jellyfin.md)).
- **Without a provider**: no one has Live TV in the navigation;
  administrators add one from Settings → Live TV. An address to Live TV
  takes administrators there, to Add a provider, and tells others it
  isn't set up yet.

## Requests and the calendar

Requests come in phase 7, through Radarr and Sonarr and without
approval; phase 8 adds approval for other members. The calendar is in
version 1.

- **Request** (phase 7): one button, for a profile allowed to request
  ([accounts.md](accounts.md#limits)), on a work, on a show's missing
  seasons, and wherever a title that isn't here is met, in the places
  [automation.md](automation.md#phase-7-requests-through-radarr-and-sonarr) lists; a show by
  season, all of it, or its coming episodes. It goes straight to Radarr
  or Sonarr, and the work's page shows their progress until it arrives.
  A title that isn't here has a page of its own (title, year, poster and
  overview from TMDB) with Request; a card that isn't here says so, and
  opens it. A downloading request reads "On its way", not to be taken
  for offline downloads ([DESIGN.md](../DESIGN.md#requests)).
  Built: on a film's or show's page the button gives way to the request's
  state, with a bar while it downloads, who asked and Remove request; a
  missing season says how many episodes aren't here, with Request season
  N, and its tab is marked; once asked for, its tab shows the request's
  state, who made it, what it covers when that's more than the season, and
  Remove request, which takes all of it; what came for a request and has
  gone since is offered again, a season's beside the state while others of
  it are on their way; a box set's films that aren't here, a
  person's other work, More like this, My List and Home's My List row
  show cards that aren't here, each with Request and its state after.
  An administrator lets a member's profile request with Requests in its
  limits' Can do tab (the Wanting limit), shown once a library takes
  requests, and What … can do says whether it may.
  The words for a state and its failure come from the server's codes
  (`download_failed`, `import_blocked`, `ignored`, `removed`,
  `not_searched`, and for administrators `not_found`).
- **Requests page** (phase 7): the profile's requests and their state
  (requested, searching, downloading, importing, available, failed with
  why), grouped as couldn't get, on the way and ready to watch; for
  administrators, everyone's too, with Remove. The bell also announces
  ready requests. From phase 8, also
  waiting for approval and declined, approving and declining, and the
  approval rules. Built: Yours and, for administrators, Everyone's, each
  request with its poster, what was asked and for which library, who
  asked and when, its state and bar, and Play, Request again or Remove;
  a member's page and its navigation entry stay while it has requests,
  though it may make no more (Wanting turned off, or no library it sees
  taking them); empty, it says "Nothing requested yet" and leads to
  Search (to Discover until Discover went, in RQ10; from RQ11, to
  Search, or to the rows below in its place); its
  requests are read 200 a page, every page, as cards elsewhere show a
  request's state by them;
  it's read again every 15 seconds while one is moving, besides the
  event stream. From RQ9 (built in RQ11, the flag in RQ10), the
  page is in two:
  - **Requests** (`#requests`) leads with one row, **Your requests**,
    the profile's own as cards in the shape of the rows below it, each
    with its state on the card: a bar on the poster and "On its way ·
    42%" while it comes, Requested or Looking for a copy, Play once
    ready, "Not here" and Request once it has been deleted, "Partly
    here" beside Play when only some of it has, "Can't play right now"
    while its files can't be reached, and, when it couldn't be got, "Couldn't get it" with the
    warning mark, which opens All requests at its line (`#requests/all/<id>`; why,
    Request again and Remove are there, in the words the page already uses;
    the title's own page would hold only its state). Couldn't get
    first, then on the way, then ready and not yet watched, then what
    isn't here any more, each newest first; Following (unless it couldn't be got) and watched requests stay off it. Its heading's
    link, **All requests**, is Home's "All of My List" link. With none
    of these the row is left out and the page opens on the rows to
    request, an **All requests** button (secondary, small) in its head
    while there are any requests to list (Yours, or anyone's for an
    administrator). A profile that may not request but has requests
    sees the row and the link only; with nothing on the row, "Nothing
    on its way" and All requests. Everyone's isn't on Requests.
  - **All requests** (`#requests/all`, and Everyone's at
    `#requests/all/everyone` for administrators; `#requests/everyone`
    opens it) is the list the page held: "← Requests", then Yours ·
    Everyone's, the groups, each request's row, and Play, Request,
    Request again and Remove. It's under Requests in the navigation, which stays
    highlighted. Five groups: couldn't get, on the way, ready to watch,
    **Not here** (all of it came, and has been deleted since) and
    **Following**, a request for a whole show or its coming
    episodes, which stays until the show has ended and all of it has been
    here, or failed, for 30 days; it shows its state as the others do
    (Requested, "As each one airs", or "Waiting for a copy" while the
    whole show, or a season asked for besides its coming episodes, has
    something out that isn't here, On its way for an episode). A
    request for seasons alone says the same: "Waiting for a copy", then
    "As each one airs" once only episodes still to air are
    missing. Failed, it's in couldn't get with the rest. Every group is
    newest first (ready to watch by when each arrived, the rest by when
    asked, a request asked again counting as new) and shows every request.
  - **Request** on a request asks for what of it has gone (the film, or
    the seasons with episodes gone), into the library it went to, for a
    profile that may request. An administrator's on someone else's
    makes a request of their own. What's gone only for now
    ([automation.md](automation.md#as-built-requests)) isn't offered.
  - A **watched** request leaves Yours (the row and All requests): a
    film once the profile it's Yours for has watched it, seasons once
    it has watched every episode it asked for, of those it sees. The
    request itself stays as it was (kept as long, the state on the work's page, Remove);
    only its place on the profile's own pages changes. On Everyone's it
    stays until it goes, as the household's record, its line saying so
    ("Since yesterday · Watched", or "Watched by Alex" when more than
    one asked). Yours counts what Yours shows; a member's page and its
    entry stay while Yours has requests, an administrator's while
    anyone's do.
  - Administrators learn of other people's requests that couldn't be
    got from [Needs attention](../DESIGN.md#needs-attention) ("Couldn't
    get Past Lives", who asked and when), which opens Everyone's at its
    line.
- **Rows to request** (RQ9, built in RQ11, in Discover's place): under
  Your requests, for a profile that may request titles that aren't
  here, rows of them only, each a card with Request, the year under its
  title and no "Not here", which every card on the page would repeat:
  Trending this week, Popular, Coming to cinemas (each card with its
  date, "Out December 4") and More like what you requested
  ([catalog.md](catalog.md#requests-rows)), as Home's shelves. Each row's
  heading has See all (RQ12) when its list holds more than the row
  shows, as Home's "All of My List", which opens
  the row's whole list as a grid (`/requests/list/<kind>`, under Requests
  in the navigation, "← Requests" back), each card with Request and
  keeping its state until the page is opened again; with nothing left,
  "Nothing to request" and Search, and with no TMDB connection an
  administrator's Go to Connections. With no
  requests in progress the page leads with the rows,
  with no empty state; with neither, "Nothing requested yet" and
  Search, or, with no TMDB connection, an administrator's Go to
  Connections and a member's line about missing seasons. A title
  requested from a row keeps its card, with its state, until the page
  is opened again. Discover (built in RQ6: rows of what's here and not
  here, in the sidebar after Live TV and at the head of the phones'
  Libraries sheet) goes; its old address opens Requests for a profile
  with rows to request, else Home.
- **Calendar (planned)**: episodes and recordings to come (and, later,
  releases), by week or month, for the shows the profile follows, with a
  list on phones; administrators can see everything. A button gives the
  profile's calendar feed for other calendar apps
  ([automation.md](automation.md#the-calendar)).
- **Follow**: adding a show to My List follows it, and says so; a
  followed show's page says "Following", and its More menu has Follow
  and Stop following
  ([automation.md](automation.md#following)).

## Casting and remote control

The device picker identifies TVs and computers with distinct icons alongside
the device name and playback protocol.

- **The cast button** lists what the profile may cast to: the account's
  other players, and the household's Cast and AirPlay devices (and DLNA
  TVs, if DLNA is taken on) for home accounts ([casting.md](casting.md#who-may-cast)). Choosing one moves
  what plays in this browser there, and makes it where this browser's
  Play and Resume send things: each says the device's name and casts
  there. A collection's, playlist's or box set's Play goes there too,
  naming the list, so the queue there carries on through it (a Jellyfin
  app is sent the list's titles after it, for its own queue). Shuffle,
  Play in another order than the list's own, and a hidden box set's Play
  go there with the titles that follow, up to 100. This browser (first in the list, and in a Play button's ▾), or
  the same device chosen again, sends Play back here and stops nothing:
  the server casts, not the browser, and each cast is a session of its
  own ([casting.md](casting.md#the-cast-session)), so several devices
  can play different things at once. While Play goes to a device, the
  cast button names it; a Play button's ▾ says where Play goes, with
  Change, which opens the cast button's list. The menu stays available for discovery and remote control in TV layout.
  Changing layout never changes where Play goes.
- **Moving a film or an episode from its player**: the player has a cast
  button too, as the live player does, while there's a device to move to and
  the title plays. Its panel, "Watch Heat on", lists This browser, then the
  devices the cast menu does, without the browsers it folds under More.
  Choosing one there or in the cast menu does the same:
  - The title pauses here and a card says it's starting on the device, with
    Keep watching here. It goes on there from the same place, with the same
    copy, audio and subtitles, and its queue with it, to a device, another
    browser or an app. The
    quality is the device's own. A device that wants a PIN asks for it over
    the picture, with Keep watching here until it's typed.
  - Once it plays there the player closes, back to the page it was opened
    from, and a screen reader hears "Playing Heat on Kitchen TV." The work's
    page says so in a line under Play while Play goes to that device.
  - If the device doesn't play it, or Keep watching here is chosen, it plays
    on here (paused, if it was) and Play goes back to This browser. A
    failure says why. Stopped from another remote before it began, it stays
    paused here and says nothing.
  - Its session here goes on until the device plays it, but ends as another
    browser or app is told to play it, or where a limit has no room for both
    ([casting.md](casting.md#casting-a-title)). To play on here it's then
    asked for again from its place, once a cast given up has let go; paused,
    as Play is pressed.
  - The small player has no button of its own: the cast menu moves what it
    plays, and a line in it says how that goes. It opens whole only for a PIN.
  - Closing the player, or playing something else here, while the device
    starts gives that cast up, by its name
    ([casting.md](casting.md#casting-a-title)): what played there before the
    title reached it plays on. Another device chosen meanwhile takes its place. A channel moved to a
    device from its remote leaves the title here.
  - A title played from its download has no button, as the server casts and
    has no part in that. Nor is there one with nothing to move to, or nothing
    the profile may use. The server is asked to look for devices as the player opens and
    while its controls show, at most once a minute.
- **AirPlay PIN**: when a device wants one, the web client asks the server
  to have it shown and takes the code
  ([casting.md](casting.md#airplay-pairing)).
- **Controlling**: each cast, or anything playing on another of the
  account's players, is listed under Now playing in the cast menu with
  its own controls (pause and stop there) and what's next ("Next: The
  Holdovers · 2 more"), which opens that device's queue in the menu, as
  the player's panel has it, with Back, and shown as a bar with its
  controls (play, pause, seek,
  tracks, volume where it has it, stop), through the remote socket
  ([api.md](api.md#remote-control)).
- **Synchronized playback** follows the [session API](api.md#synchronized-sessions).
  Only the tab that receives the plan opens the player. A focused tab
  cannot take over a plan sent to another. The ticket stays in memory.
  Returning to that address after the session ends or reloading it goes
  Home, or to Downloads if offline. Rejoining takes a new selection.
  - The player measures the server clock with three round trips, using
    the midpoint of the shortest. It repeats the measurement every 30
    seconds and when the page wakes or comes to the front. Until it knows
    the time, it can load a stream but cannot start it.
  - **When another player joins this browser** through the shared
    coordinator, only the tab that advertises
    [attachment support](api.md#attaching-to-a-running-browser)
    can take its ordinary play into a session. Keep the same player,
    source, sound choices and place. The stream is already loaded.
    Exclude time spent watching from the startup delay reported on
    the first pause or seek. Follow the shared queue while
    joined. The original tab keeps its ordinary address and reload
    behavior. Reload leaves the session and never reuses its ticket.
    A brief [socket interruption](api.md#attaching-to-a-running-browser)
    keeps the original media element and its stream in place.
    When the last newcomer leaves, [return to ordinary playback](playback.md#joining-without-interrupting-playback)
    without reloading. Listing available plays changes nothing here.
  - **Joining from this browser** is a later proposal. A person could
    choose **Join playback**, select a running device or session
    and watch in this tab. Use the [web join API](api.md#joining-from-a-browser).
    Leave stops playback here while the other players continue.
    Keep the current casting destination and saved groups unchanged.
    If [watch parties](playback.md#watch-parties) are added, separate
    **Your playback** from **Watch parties** in the picker. Show the
    latter only when the profile has an invitation it can accept.
  - For a new stream the player uses its ticket to ask for the work as
    this profile, with this device's capabilities. After a lost answer
    it retries for an unplayed stream.
    If that finds none during a change, it retries with the original
    stream id in case the first request never reached the server.
    A retry after a stream fails, a track choice or an Automatic quality
    change keeps the ticket and names the stream it replaces. The
    player never tries an independent play or a download instead.
  - Prepare and Pause hold the picture at the place in the plan. Play
    starts there at the agreed time, allowing for the measured delay
    and catching up if late. A new revision cancels that start. A speed
    correction or a status change alone leaves the start and place alone.
    The player reports its measured position and speed on the same
    socket on changes and once a second, including while paused. The
    usual stream reports still supply Automatic with measurements.
  - The controls, keys and system media controls send pause, resume,
    seek, next and stop to the shared session. Previous seeks to the
    beginning. The server advances the queue when playback ends. The
    owner's profile uses the shared session id for the queue. Volume,
    mute and tracks stay local. If the browser refuses sound, the player
    retries muted and offers its usual sound control. If that fails,
    it waits for a press. A hidden replacement that cannot start muted
    fails so the previous player can carry on.
  - An idle browser joining a paused session reports ready once the
    player can show the picture. A hidden replacement reports buffering
    while paused and can prepare again on resume. A browser watching
    Live TV here declines a paused join before requesting a movie stream.
    A remote controlling a channel elsewhere can still join.
  - When changing groups, the previous player stays until the incoming
    one reports playback. A failed attempt can return to the earlier
    plan. Stop and a title the profile can't see close just the named
    session. Losing the socket or switching profiles drops both plans.
- **Device groups** ([synchronized playback](playback.md#synchronized-playback)).
  In Casting, **Select multiple** opens a checklist headed **Select
  multiple devices**. It includes This browser and other eligible
  devices. Choose **Use 2 devices** for one session or **Save group**
  to name the selection for the account. The count follows the
  selection. Back discards unfinished changes.
  - **Device groups** lists saved groups between This browser and
    **Other devices**. Choosing one sets where Play goes. If some are
    offline, show the available count and review the selection before
    using it. Keep offline devices visible when editing. **Edit** changes the name or
    membership. Confirm **Delete group** by name. Saving, editing and
    deleting do not start or stop playback.
  - The work's one-time menu and the player's move menu offer groups
    with all members available. Live TV keeps its individual choices.
  - A device needs both availability and timing support. A saved choice
    sends the group and version with the exact players in selection order.
    If the group changed or a device can no longer join, choose again in
    Casting. A profile with viewing limits can use groups and one-time
    selections. Only unrestricted profiles see Save group and Edit.
    An edit keeps hidden members and counts them toward the limit.
  - **Now playing** has one row per session with shared controls, one
    queue and a **Devices** button with the active count and sync
    status. Apply changes there for this play only. Offer mute on
    supported players and identify TVs that control their own sound.
    An open player can join a session from its menu. The session keeps
    the name it started with. Without a saved name it shows the device
    count, or the last player's name when only one remains. Starting
    a session waits for the players. If some fail to start, check
    **Devices** to add them back. Bosh never sends separate plays.
- **Being controlled**: an open web client player is itself a player
  others of the account can control, and a receiver: "Play on this
  browser" from another device starts here. Every signed-in page holds the
  remote socket, hidden or not, so a tab in the background still obeys
  (a browser may still refuse to start sound without a tap there). A
  remote's Play opens the player at the work as this browser's own Play
  would, with this browser's session, so the place is kept as for any
  play ([playback.md](playback.md#sessions)).
- **One row a browser**: a browser's tabs are one player, listed once,
  by the browser's id ([api.md](api.md#remote-control)); what it's sent
  goes to its tab that plays, else the one focused or shown last (each tab
  says when it comes to the front). This browser's other tabs aren't
  listed; while one of them plays and this one doesn't, "Playing in
  another tab" shows under This browser, with what plays and Pause or
  Resume and Stop, which reach that tab. A browser is listed by its one
  name, given it under Account → Apps and devices or on the Downloads page
  ([playback.md](playback.md#an-accounts-devices)), else by its
  browser and system ("Safari on Mac"), with when its record says it was
  last used under it ("Used 2 days ago") to tell browsers of the same kind
  apart (Safari profiles, a private window, a web app, another Mac), or
  "A browser" with the same where the server knows neither.
- **Icons**: a computer for a browser, a TV for a Cast or AirPlay device,
  and for a Jellyfin app a TV where the server says it's on one (by the
  app's own name and its device's as it gives them, whatever the person
  calls the device), else a phone.
- **The order**: This browser; then what plays and the browsers used in
  the last day (and the one chosen), what plays first, then the latest
  used; then the household's Cast and AirPlay devices and Jellyfin apps,
  by name; then More, folding the browsers not used for over a day
  ("2 browsers not used today"), which lists them, latest used first.
- **The one chosen** is kept for the tab, by its browser: the same
  whichever of that browser's tabs is open, and as its tabs reconnect (a
  tab keeps its own id for that; a tab that was duplicated gets one of its
  own as its copy connects). A switch of profile keeps the socket, as the
  new profile. While it isn't open, Play
  and Resume say so and wait for it rather than playing here; This
  browser, or "Play here" under ▾, plays here.

## Account

Under the profile's picture → Account:

- **Profile**: name, picture; **Appearance**: the theme and font set, each
  shown in itself, and the text size (Standard, or Larger: the interface
  text 15% larger, on a TV 15% above the TV's own sizes), saved as chosen
  and redrawing Bosh at once, beside this browser's light or dark; language, subtitle and audio preferences
  (Your language: the server's, named as it is ("The server's
  (English)"), or a language; it's titles' and summaries', and audio's
  and subtitles' unless they're chosen. Where Bosh has no translation for
  Your language: with one language shipped, "Bosh is shown in English",
  said, as there's nothing to choose; with more, Show Bosh in: This
  browser's, a new profile's, or one of the languages it ships, each in
  itself. Audio: Your language, named as it
  is now ("Your language (English)"), a new profile's; The original
  language; or a language; its hint says what plays when a copy hasn't
  it, [playback.md](playback.md#audio). Subtitle language: Your language,
  named alike, or a language);
  **Playing**: Autoplay, on by default (the next title in the queue after
  a 10-second count; [playback.md](playback.md#the-queue)); PIN; the order of its libraries, by dragging or by each one's up and
  down buttons, and which to hide from
  Home and navigation ([catalog.md](catalog.md#peoples-data)).
- **Profiles** of the account (main profile): add, edit, remove, their
  limits within the main profile's own. A profile's page, here and in
  Settings → Users, is the limits editor's three tabs, each its own
  address: Sees (the profile's own address: libraries, the age limit,
  labels), Can do (`/can-do`: playing, downloads, Live TV, Requests) and Profile
  (`/profile`: name or role, PIN, removing), with What … sees beside every
  tab on the desk and a TV, and on a phone over Sees alone, closed to its
  count. Its lines lead to where each is changed. The server words them
  (the age line once, by the rating it's set by or the server's country's
  rating for the age; [accounts.md](accounts.md#limits)), and the client
  the downloads, Live TV and Requests lines
  ([DESIGN.md](../DESIGN.md#the-limits-editor)). A profile without limits
  (an administrator's, the owner's) is one page.
- **Sign-in**: change the password (it asks whether to sign out elsewhere,
  checked by default; [accounts.md](accounts.md#passwords)), passkeys,
  two-step sign-in, the single sign-on identity and the Tailscale user
  linked (link or unlink, after confirming it's them; the last way in
  can't be unlinked). An account with no password says how its Jellyfin
  apps sign in (Quick Connect, an app password) and can set one.
  Two-step sign-in shows when the app was set up and the recovery codes
  left, warns when two or fewer are, and says when the app stopped;
  turning it on shows the app's QR code and key (its secret asked for
  once as the screen opens, never again by reading answers again, so the
  code scanned keeps working), then the recovery codes;
  moving to another app, new recovery codes and turning it off each ask
  for the password and a code first. With two-step on, changing the
  password asks for a code too; with password sign-in off, a line says
  the password is kept for when it's on again.
  Passkeys: each named, with when it was added and last used, renamed
  and removed; adding one asks the password (and second step), and
  works only at the address passkeys belong to, with a line saying
  where that is elsewhere ("Passkeys need Bosh's address" and a link to
  this page there, at the address on this network). Turning two-step on offers the account's
  passkeys in place of an app.
- **Email**: a separate page under Your account, between Sign-in and
  Sessions, for the main profile only. Show the optional
  [account email](accounts.md#account-email) with verified and pending
  addresses clearly labeled. Offer add, change, resend, cancel a pending
  change and remove as applicable. Allow saving without a mail server
  and explain when verification is unavailable.
- **Sessions**: browsers signed in, with where and when; sign out one or
  everywhere.
- **Apps and devices**: This browser's name, which the cast menu,
  Downloads, Activity and the queue list it by (empty for its own, its
  browser and system; saved as it's left, by any of the account's
  profiles; the same name as the Downloads page's Rename on This device;
  [below](#casting-and-remote-control)); app grants, Jellyfin tokens, app
  passwords (new: named, shown once, with what it's for), tool tokens for
  administrators; each ended on its own
  ([accounts.md](accounts.md#apps-and-devices)).
- **Quick Connect**: enter a code, for every profile
  ([above](#signing-in)); beneath it, Adding Bosh to an app: Bosh's
  address and the address on this network, each with Copy
  ([remote.md](remote.md#one-address)).

- **[Notifications](notifications.md#choosing)**: choose Bosh and Push by kind,
  set a daily pause and the time zone, subscribe this browser and send a test.
  Administrators also set the daily summary time. Security notices have no switches.

[Your data](accounts.md#disabling-and-deleting) is planned.
For eligible main profiles link to Account → Email for the account's
email. Other profiles cannot see the address or use it for delivery.
For services available to the active profile, show the fixed ntfy server with
a topic and optional token, or accept a Discord webhook only at the
official endpoint. Account security notices stay in Bosh, with web push
and verified email only where available. A saved destination that loses
access shows Paused and offers only Disconnect.

A profile that isn't its account's main profile sees only its own pages
(Profile, Quick Connect, its own Apps and devices, and Notifications), with a line saying the main profile looks after the account; it never sees its own limits, nor the
libraries they leave out.

## Administration

Each Settings area has a **Guide** link beside its heading. It opens the
relevant [public guide](user-documentation.md#finding-a-guide) in a new
tab so the administrator can keep working in Bosh. The link uses a fixed
destination and sends no referrer, server address or account details.

Settings, for administrators. Opening it doesn't ask anything: when an
administration request is refused because administration hasn't been
confirmed in the last 4 hours
([accounts.md](accounts.md#confirming-for-administration)), the client asks
for the account's password (and code), a passkey or a single sign-on
sign-in in a dialog naming who's signed in, then sends the request again
once. A single sign-on sign-in leaves for the provider and comes back to
the page, confirmed, where the change is made again. Requests refused together share one prompt, and the same prompt
serves administration outside Settings (Scan, Add a library). A read the
page makes by itself asks only on an administration page (Settings,
Activity, setting up); elsewhere its refusal is the answer, unless the
person asked for it (a collection's See as, choosing a folder). Once the
prompt is canceled, what the page asks again by itself doesn't open it
for 4 hours, or until the person opens another page. What they do there
(Try again, a filter, a change) still does. The top bar's check for a
proxy to trust, every minute, and the DNS notice's, every 30 seconds,
never open it. The
profile's own settings and the account's pages never ask this. Each
area says what it does in a line, and
draws its own forms: a connection's too, each integration's written for it
rather than made from its schema
([integrations.md](integrations.md#the-traits)). The areas are listed in
four groups: Media (Libraries, Moving in, Playback, Live TV, and
Automation once a Radarr or Sonarr connection exists, or while the first
is added from Connections), People (Users), This server (Server, Network,
Connections, Other apps) and Upkeep (Backups, Logs). An area is added to
Settings when it's built, not shown early: Sharing joins People, Servers
This server, and Notifications Upkeep, with their phases.

The forms that add a library or a Live TV source, make an invitation, set
up an address, trust a reverse proxy, connect Radarr or Sonarr, or sign in
to Schedules Direct or Plex take focus to the first field in error once
the error is drawn. So do TMDB's key when TMDB refuses it, a cast device's address, the backup,
places and recordings files and folders, a passkey's name, the PINs
typed when moving in, changing a password, and the password and code asked for
by two-step sign-in and before a passkey is added. When the server refuses one, focus stays with someone
who has gone on to something else meanwhile, and a failure of no field
moves nothing: TMDB that can't be reached or found is said below its form,
since the key may be fine. The sign-in page's second step empties the code
then too, so focus goes back to it, for someone still there.
Handing over ownership, changing an email address, a sign-in provider's
form and its question before a change do the same.

Every form that asks for a code waits after too many wrong ones: none is
sent until the time the server gave is up, which is said once, and the
form comes back by itself, without the wrong code. A passkey still works
meanwhile, and what it came to is said beside the wait. While the
browser's passkey window is open, Cancel, Back and Escape close it. A
passkey used or made after that isn't sent, and the browser is told to
forget one it had already made (`web/src/passkeys/window.ts`), as it is
when the passkey isn't named and saved. It isn't told to where the
server may have it: the answer to saving it was lost, or the server
failed. The list is read then, and again before each try after: there,
it's added as usual, under the name typed by then. Should it have turned
two-step sign-in on, the page says to make new recovery codes, as only
the lost answer had them. Not there, the form says the browser may hold one Bosh doesn't have.

Once a password, a code or a passkey is sent, the rest of its form waits
for the answer: the fields are read-only, Enter does nothing, and Cancel,
Back, Escape, the other ways to answer and any tick are off. That's so at sign-in's
second step, in each question before a change to an account, and in
confirming for administration. A dialog whose answer may be recovery
codes, shown only then, waits for it too. So does setting two-step sign-in up at
sign-in: the app instead of a passkey or a passkey instead of the app, Sign out and
Not now are off while the first code or the passkey is saved. While the
browser's passkey window is all that's open they still work, and close it.

A server that can't be reached fails these forms, and signing in, at once,
as it does [every change](#when-things-go-wrong). The password stays to be sent
again. Once a password an administrator set is changed, or the recovery codes are
kept, going in asks the server who's signed in and which profiles there are. If it
can't be reached then, the page stays and says so: the codes are still shown, and
the changed password isn't sent again. Pressed again, it goes in. After signing in,
with no answer about the profiles, Bosh opens without asking who's watching.

Recovery codes due to an account whose passkeys met Require
([accounts.md](accounts.md#two-step-sign-in)) are made as their page opens, and only
that answer has them. The page stays once they're asked for, though who's signed in,
read again, says none are due. With no answer it says so, with Try again. If they were
made then, it says they couldn't be shown and to make new ones in Account → Sign-in.
This browser remembers that they may be lost, as it does when the page is left
before they're answered, so the page loaded again says it too, until it's read or
the account is shown recovery codes in any tab. Made before they
were asked for here, none were lost, so it goes in.

An answer is about what was sent. In Radarr's and Sonarr's forms, a
passkey's name, and a Plex server's address and token, what is typed while
Bosh asks stays as it is: the answer
doesn't clear it or mark it, though why it was refused is still said, and
Radarr or Sonarr is still to be tested. A Plex server picked while another
is connected stays picked, and **Continue** connects it; an address typed
for one is never sent for another.

When Radarr or Sonarr doesn't open, the reason the server gives says which
field to mark: the API key it refused, or an address where nothing, or
something else, answered. The words stay under Test and describe the
field, until the address or key changes. A reason that could be either, or
neither, marks none: "Radarr answered, but it's having trouble. Try again
in a moment." when it answers that it's busy or failing.

Add or Test pressed while Bosh still looks for tuners opens **Not listed?
Enter its address** and asks for it. A tuner found after that is chosen,
even by a later search, unless a tuner was picked, that part was opened or
folded by hand, or an address has been typed. With several found and none
picked, the first listed stays the one chosen, whatever order a later
search lists them in. When the address typed there
is what doesn't open, by Add or by Test, the part opens, the address is
marked and it takes focus, unless a tuner was chosen instead meanwhile.

Leaving the mail server's form, Schedules Direct's sign-in or matching, a
large source's channels, or adding a library, a Live TV source or a
notification service while it saves (Cancel, Back or another page)
doesn't undo the save: what was saved is listed, and nobody is brought
back or told, except that setup says which library it added. The same goes
for signing in with Plex, choosing the server to move in, starting the move
and moving in again: the server chosen is kept, for the page to carry on
from, a plan already open becomes that server's, and the move starts.

Signing in with Plex again keeps the choices made for a move only for the
server they were made for. Signed in to another, its own start over at
Libraries.

A confirmed administrator starts ntfy or Discord from **Connections**.
In **Connections → Mail server**, an administrator can test and save
one outgoing server, check it again, replace it or confirm disconnection.
A failed test leaves the form intact. The saved view shows the host,
port, encryption and sender. Replacement starts with empty sign-in fields.

For notification services, open the first setup in **Notifications** and list
that area in Upkeep during setup. Cancel or Back discards the draft.
Once one is added, Connections links to Notifications for changes and
for adding the other. A configured mail server or an email audience
waiting for one also keeps Notifications listed.

In **Notifications**, choose **Off** (the default), **Administrators only**
or **Everyone** independently for ntfy, Discord and email notifications.
Both enabled modes allow shared administrator destinations for ntfy and
Discord. Confirm a change to the ntfy HTTPS server because it clears
all topics and tokens. Keep SMTP setup, tests, editing and disconnection
in **Connections → Mail server**. When email notifications are enabled
without SMTP, **Set up email** links directly there. Cancel returns to
the email audience when setup started in Notifications. A configured mail
server links back to notification preferences. Changing availability
leaves the mail server configuration intact.
See [notifier settings](notifications.md#the-notifier-role).

| Area                 | Holds                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Server               | Name, language, country, time zone, artwork on the sign-in page, the server id's fingerprint, a new identity key, updates (checked only when turned on), metrics, storage and clean-up, the support bundle, restart                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Libraries            | Libraries and their shared order, their locations on any backend, scans, files with problems, the Duplicates list                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Moving in (phase 1c) | Moving in from Plex: signing in, what was found, the move's progress, its report for a week, moving in again and undoing it ([moving-in.md](moving-in.md))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Connections          | Manage the shared [mail server](integrations.md#mail-server) here. Add Radarr and Sonarr here and manage them in Automation. Add ntfy and Discord here and manage them in Notifications. Each connection has its settings, health and Test action. Saved secrets are never shown.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Live TV              | Providers (with Sort groups A to Z), channels and feeds, groups (renaming, merging, hiding, their order), guides, connections and the reserve, recording rules' defaults                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Automation           | Radarr and Sonarr (phase 7): each with its health and why, added by its address and API key, tested before it's added (Test keeps nothing; Add makes the connection, and where its answer was lost, Add again goes on with the one it made and Cancel removes it; a new one is named apart from those there, "Radarr 2"), its health pill saying a refused key as Key refused, its quality profile and root folder chosen from what it has, its webhook's address (the server's own address on the way to Radarr or Sonarr, or the browser's where it has none) to copy into it and make again, and removing it; where each movies or shows library's requests go (a connection and root folder, or nowhere). A connection added gives its kind's libraries with nowhere to send requests to it ([automation.md](automation.md#phase-7-requests-through-radarr-and-sonarr))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Playback             | The transcoder (its address, hardware, limits), video conversion on or off, subtitles, the space for converted downloads (`conversions_budget_gb`: a number and GB or TB, 1 GB to 100 TB, decimal, kept in whole GB, 50 GB by default, with what's in use; [DESIGN.md](../DESIGN.md#downloads)), and when a disk is low (`low_disk_gb`, `low_disk_percent`; [ops.md](ops.md#disk-space))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Network              | Reverse proxies, after the address's summary: the proxies Bosh believes, each with its last request, how this browser's request is seen, a nearby proxy to trust, adding (refusals said on the field, an address on the internet asked again) and removing (asked first when in use, saying when everyone through it would then count as home), for the owner alone; read-only for other administrators and when the configuration sets the list, naming where ([remote.md](remote.md#named-proxies), [DESIGN.md](../DESIGN.md#reverse-proxies); built, including the owner's link from Needs attention in the bell); Address, a page of its own (**Network → Address**, `/settings/network/address`; summarized first on Network's page, both addresses ranked, each with Copy): Bosh's address ("Use bosh.example.com at home and away") and, smaller beneath it, the address On this network ("For a TV or app at home"), how it's reached (Home only by default, HTTPS at home only, Tailscale, Tailscale Funnel, a reverse proxy with a domain), each way's guide, and the checks from away (a QR code for a phone) and from home, each with its report and what to do about a failure, or about a proxy that hides where a phone is, which the owner can trust there ([remote.md](remote.md#the-check), [DESIGN.md](../DESIGN.md#boshs-address); built, including "Watch away from home too?" and the daily DNS check); the server's addresses, the player address, relays (its own, others, n0's with what it means), private networks only for paired servers ([pairing.md](pairing.md#connections)), asking a paired server to check, announcing this server to paired servers on the local network, casting on or off and devices added by address ([casting.md](casting.md#finding-devices)) and AirPlay pairings with Forget ([casting.md](casting.md#airplay-pairing)), built; places for addresses: on or off, DB-IP's list or a file, its state ([ops.md](ops.md#places-for-addresses); built) |
| Users                | Accounts and profiles, roles, limits, [invitations with optional email](accounts.md#email-invitations), its Sign-in tab (requiring two-step sign-in, with how many accounts have a second step; single sign-on: the provider, which the owner alone sets up, checks and tries; automatic accounts for nobody, anyone or a group, administrators by group, signing out at the provider; password sign-in, which the owner turns off while the provider is on; and Tailscale sign-in), an account's two-step, which an administrator turns off for someone who lost their devices, home accounts for casting; built but for home accounts ([casting.md](casting.md#who-may-cast))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Other apps           | Jellyfin apps: Quick Connect on or off, and answering apps looking for servers on or off, with why it can't when another program has UDP 7359 (built; the rest later), profiles on the sign-in screen ([jellyfin.md](jellyfin.md)); the Plex-compatible API for tools on or off, and Plex's own port (32400) ([plex.md](plex.md))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Notifications        | Service availability, ntfy server and optional shared administrator destinations. Email setup links to Connections.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Backups              | When they run, where, restoring, the passphrase for the keys                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Logs                 | The server's and the transcoder's logs, oldest first like a terminal, opening on the newest line and following new ones; filtered by level, area, time and words; one request's lines from both logs by its request id; an area logging more for an hour; copying the lines shown, with titles and paths swapped for placeholders, for a support request ([ops.md](ops.md#logs), [DESIGN.md](../DESIGN.md#settings--logs))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |

- Changes save on their own where they can be undone, and ask first where
  they can't (ending a pairing, deleting an account).
- A setting that needs a restart says so, and offers it.
- Restoring a backup names what it replaces (everything since the backup,
  and who's watching now), says that the server is backed up first, asks
  for the backup's passphrase, and names its action ("Replace everything
  with November 24's backup"); then the window shows the restore's steps
  until the sign-in page returns.
- As built, Settings lists the twelve areas of the four groups above.
  Of Server it has the name, language and
  country, the time zone (any IANA zone, or the computer's, named, to
  follow it; a saved one Bosh doesn't know is said, with **Use the
  server's own** to clear it), how long History is kept and background work's quiet hours;
  Connections shows the TMDB key (built in, yours with its last four
  characters, or missing; read-only when the server's environment sets
  it) and offers to add the first Radarr or Sonarr
  connection. Once one exists, it links to Automation to manage them.
  Changing the language or country says what's fetched again in the
  background. Network and Other apps have what their rows say is built.
  An area shows only what's built: no note of what comes later, no
  disabled stand-in for it, and its line says what it does today.
- Libraries has three tabs, each with its count: Libraries, Needs a match
  and Files with problems ([scanning.md](scanning.md#needs-a-match)). A
  library's card shows its scan as it runs (the stages found, read,
  grouped, identified and fetched, each with its count, and the time
  left once known, else "Working out the time left…"), else when it was
  last scanned; each folder's row says how it finds changes, its last
  scan and files, and, offline, since when, with Check again and Forget
  for files gone for good, which asks first; a folder holding its missing
  files says how many, with Forget for those alone. Needs a match lists each
  movie or show waiting with its path (a show's folder, one row for all its
  episodes), what was read from it, and the candidate
  list ([DESIGN.md](../DESIGN.md#the-candidate-list)), with the works
  named alike in its folder ticked to go with a choice; a choice is said
  where the work was. A work to be looked up again (its library changed
  language) says so, or "Waiting for a metadata provider (Settings →
  Connections)" while none is set up. Its search, look-up and choice are
  Fix the match's routes. Try again now, on a file with problems, keeps
  focus while it asks and while the file is tried; once the file leaves
  the list, focus goes to the next file's, the one above, or the tab with
  no file left. Seek previews' progress is one line under Libraries' tabs
  ("Seek previews: 941 of 7,162 made, about 47 nights to go." with See
  Tasks); how the work goes is Activity → Tasks', quiet hours are
  Settings → Server's, and each library's kinds are on its Edit page
  ([DESIGN.md](../DESIGN.md#background-work)). Not yet: Undo after a
  choice.

## Activity

What's playing, what the server is doing, and what was watched, for
administrators, confirmed as for [Administration](#administration). Its
own area at `/activity` updates live and gives its cards and charts the
full page width. The sidebar has **Activity** above Settings for
administrators, with what's playing ("5 playing", and a dot on its icon
that stays when the sidebar is closed to its icons); on phones it's in
the user menu, under Settings. `/settings/activity` goes to it.
Settings → Playback links to it for what's converting now. Five tabs, in
the address: **Now playing** (the first, with its count), **Tasks**,
**Downloads** (with its count), the **Dashboard** and **History**. A quiet
"Live" says updates are arriving. The design is
[DESIGN.md](../DESIGN.md#activity)'s.

**Whose activity.** The owner sees everyone's. Another administrator
sees members' accounts' sessions and plays, and their own account's, never
the owner's or other administrators' accounts', which answer as not there
([accounts.md](accounts.md#sessions)): Now playing, its totals, the menu's
count and History all leave them out, and nothing says they were left out.
The server's own numbers (the processor, memory, the transcoder's load,
free space and the dashboard's charts) are the whole machine's, never
split by account or person, as `/metrics`'s are
([ops.md](ops.md#metrics)). So they include sessions the viewer can't
see, and the difference between them and the cards can show that others
are playing, and how many, never who or what; that's accepted, as it is
for `/metrics`. Tasks never names who caused a job ("someone opened it"),
only who paused a kind; a job caused by a hidden account's playback (its
previews, its season's markers) is counted in its kind with no subject,
and its id answers as not there to Run now and Cancel. Visibility is
decided as each answer or event is made: when a role changes, live cards
that are now hidden end for that viewer, and History is filtered by the
roles as they are now. A filter naming a hidden profile or device answers
as an unknown one does.

- **Now playing**: one card per session, newest first:
  - the title's picture, its name and episode, the place and length, and
    progress; Paused or Buffering on the picture;
  - who: the profile's picture and name; the device's name, as it is now
    ([playback.md](playback.md#an-accounts-devices)), and the app
    (Bosh, a Jellyfin app by name and version, Google Cast or AirPlay, and
    who cast it);
  - how it plays, in the player's play-mode words ("Direct Play",
    "Direct Stream", "Direct Stream · Audio Transcoding", "Video Transcoding", "Video
    and audio converted"); the quality chosen and playing, and what it
    sends now;
  - the copy it comes from ("From 4K · Dolby Vision"), and the server
    when it isn't this one (a paired server by name, phase 2); the
    library is in How it plays; a live channel instead shows its number
    and name on the card, "Live" or how far behind live, and the
    provider's feed and connection ("From Northwind IPTV's World 24 HD
    feed, connection 2 of 2");
  - home or away, the country in place of "Away" when the address has a
    place ([ops.md](ops.md#places-for-addresses)), and on demand the way it
    came (home network, Tailscale, a reverse proxy, the relay) with the
    place and the address;
  - **How it plays**, on demand, as the player's panel has it: why, what
    goes in and comes out (of a copy of several parts, for the one
    playing), the transcoder that converts it (hardware or the
    processor), and the last quality step.
  - what's next, when its queue holds anything ("Next: The Holdovers · 2
    more"), with **Clear the queue** beside Stop…, which empties what was
    added by hand ([playback.md](playback.md#the-queue)). Administrators don't add to
    or reorder someone's queue.

  Above the cards, the totals for the sessions shown: playing (and how
  many paused), what's sent (and how much away from home), and the
  sessions through the transcoder (and how many convert video). A disk
  below its threshold also says so here, as a caution with a link to
  Storage, so what needs a look isn't at the foot of The server. With
  nothing playing, "Nothing's playing" and a link to History (none on a
  server that has no plays yet).

- **Stopping**: Stop… on a card asks first, naming the person, title and
  device, with an optional message: none, a few ready ones ("The server
  is restarting in a few minutes.", "Someone else needs the stream.",
  "Time for bed.") or the administrator's own words, up to 200 characters.
  The player shows it as it stops ("Simon stopped this: Time for bed.");
  a Jellyfin app gets it as Jellyfin's message where the app shows
  messages, then the stop; a cast device can't show one, and the dialog
  says so. The card leaves and a line says what was stopped. A device that
  doesn't answer is said to: the session ends by itself 90 seconds after
  its last report ([playback.md](playback.md#sessions)).
- **The server**, beside the cards on wide screens and after them on
  narrow ones: the processor and memory over the last hour as sparklines,
  for the computer and for Bosh (the server, its transcoder and the FFmpeg
  it runs), each with its number now; the transcoder's sessions and video
  conversions against their limits, and how many convert with the
  hardware and on the processor; and free space, a row per disk, naming
  what Bosh keeps there (the data folder, transcoding, backups,
  recordings, the libraries' folders), with a warning under one that's
  below its threshold, saying what that affects or what to do
  ([ops.md](ops.md#disk-space)). A transcoder on
  another computer adds its own processor and memory. With Live TV, its
  connections in use against each provider's limit, a row a provider.
- **Downloads**: the converted downloads' queue
  (`GET /api/v1/activity/downloads`,
  [playback.md](playback.md#converted-downloads)), read only: every
  download still on the server, oldest asked first, by day, with when it
  was asked, what (its size and file size), who, which device, and where
  it is (queued, or waiting for room in the space for downloads;
  converting, with its percentage; ready since when; downloading to its
  device, with how far; waiting for its device after its file was
  cleared), above a strip with how many and for how many people, what's
  converting, and the space used against Settings → Playback's, all from
  the queue's answer. It asks again on `activity_downloads`, which also
  comes at each percent converted or fetched; the tab's count is read
  alone.
  Its rows follow Whose activity, below.
- **Tasks**: what the server is doing, by kind of work, never as its
  queue ([DESIGN.md](../DESIGN.md#a-row-per-kind-of-work)):
  - **A row per kind of work**, in one list: Seek previews, Scans, Reading files,
    Identifying, Artwork, Backups, the Live TV guide (once the server has
    one), Converting downloads and Clearing up downloads, and Moving in
    from Plex while a move runs, each made of the
    queue's kinds that do it. Ordering background work and Counting
    what's been watched have no card: their runs show only in Past runs
    (counting, under All kinds alone: it isn't one of the kind choices). Each says its state in plain words (Up to
    date; Next tonight, 3:00 AM; Waits for quiet hours, 3–7 AM; Working on
    …; Giving way: something's playing; Paused, by whom and when; Can't run
    without the transcoder; Nothing to do yet on a new server), how far
    the video it's on has got ("Working on … · 38 %", quietly), a
    backlog's progress with the nights left at the last week's pace, what
    its last run did and how many it couldn't, in the words Past runs has
    for it (which gathers a night's seek previews into one row), each kind
    naming what the server counts (videos, folders, files, titles,
    pictures) or, for a backup or a guide, just that it failed, with what
    failed once under the row, its failures with Try them again (seek previews'
    files, or the jobs waiting to try again with the guides and lineups the
    box names) and See which (while seek
    previews' failures are tried again, the box says how many, which it's
    on and how far, with See which only, and a polite line says what came
    of them once the last ends), and its
    actions: Make them now and Back to quiet hours for seek previews,
    Back up now, Update now (every guide, and any lineup that couldn't be
    read), Pause or Resume (only while it has work going
    or waiting; a pause is kept in the database, so it holds across
    restarts), and Past runs (seek previews': See the last 7 nights), which
    filters Past runs to the kind and moves focus there.
  - **Rows are grouped by state**, in order: Working, Needs attention
    (can't run, a failed run, failures to look at or being tried again,
    or a move from Plex that needs signing in again; a guide, a lineup or
    a library's folder that couldn't be read until it's read again or
    removed, though others were read since, said by its connection's or its
    library's name), Scheduled (waiting
    for quiet hours or a time, a failed run's next try among them), Up to
    date, Paused (and seek previews turned off everywhere); an empty group
    doesn't show. A
    row's columns are its name, what it's doing now (a scan says its
    library; its folder is the tooltip), its last run and its actions, all
    quiet buttons named with the kind ("Pause Scans"). Moving in from Plex
    says its step ("Finding titles here: step 5 of 13") with a bar, and
    Open. Narrow, a row stacks in the same order.
  - **Coming up**: quiet hours' start and what runs then, the nightly
    backup, the next guide update and the daily clearing of unused
    pictures; in quiet hours, when they end. The
    frequent checks for work never show
    ([overview.md](overview.md#work-and-the-scheduler)).
  - **The last 24 hours**: by hour, the minutes background work ran
    against the minutes something played, quiet hours behind, with a
    table.
  - **Past runs**: a row per finished run from the job record (30 days),
    newest first by day, filtered by kind and by Everything or Failed (the
    address keeps both: `?kind=previews&show=failed`). A night of a
    backlog's runs is one row, each file counted once however many of them
    named it, asked to run now or not (of the 10,000 made and 500 failed
    each run keeps; a run still going is matched once it ends), Which opening
    the videos the row counts, 10 at first, then 50 more (10 with a remote
    or arrow keys) with each Show more, from the server a page at a time,
    with "And 122 more" under them. One that made none says only how many
    couldn't be made. With none that failed either, it says "None made" and,
    if it gave way, when. Any other run says what it did, "but 2 failed"
    after it if some did, or with none done only what failed ("2 files
    couldn't be read"), and "stopped partway" after that where it stopped
    before it was through. A guide's or lineup's run names its connection,
    while there is one. A guide or lineup that couldn't be read says why where its run kept it, in the words the
    guides' page uses where they follow on ("The guide couldn't be read. There's nothing at its address or path."),
    and a download that couldn't be made says why too ("The download couldn't be made. The server couldn't convert
    it."). One that failed or gave up says its error. Show more keeps focus while it reads and
    when it can't, then gives it to the first video it brought; one that
    two pages name shows once. Failed
    leaves out a run whose failures a later run of the night all named
    again, as its count does, and Show earlier shows only while there's
    more to list, reading on until it brings a row. It keeps focus while
    it reads and when it can't, then gives it to the first row it
    brought (to its button, if it has one, with a remote or arrow keys),
    to the last row if it brought none, or to the heading with no row at
    all; a page scrolled elsewhere meanwhile stays there. A run that failed
    shows its subject's path
    and why, with Try again while its job waits to try again, which gives
    way to "Trying again…" and hands focus to it; a run some
    of whose files failed (reading) opens to them with why ("Heat (1995):
    the file couldn't be read…"), and Try them
    again; seek previews that couldn't be made show as rows of their own,
    each with Try again, which gives way in the row to how it's going
    ("Trying again: next in line", "Trying again · 38 %", the button's
    focus going to it) and then what came of it in place: "Made when tried
    again, 9:02 PM", or "Failed again at 9:02 PM, the same way." with Try
    again back. A row that leaves the list with focus in it (one made,
    with Failed chosen) hands it to the next row. Checks that found nothing, and runs that only waited,
    fold into a line at the foot of each day shown ("And 118 checks that
    found nothing new."), a day with nothing else too, but not with
    Failed. Try them again shows while a file still waits on its failure
    (`to_try`), and keeps focus in its row: on See which once any are tried,
    or on Which, in Past runs, once none can still be; else on itself. It says how many are
    tried and, for the rest, how many weren't and why ("2 couldn't be
    tried: their folders are offline."), read out and shown under it: no
    transcoder, a folder offline, seek previews off for the library, a file
    not read yet, or one done or gone since. A single Try again that can't
    says why in its row, and on the title page. A run listed as waiting
    says
    what for, with a clock: "waiting for Plex to answer", "waiting for
    files to be scanned", "waiting for room on the server's disk" (a
    conversion a nearly full disk stopped), or just "waiting". Times and days are on the server's clock, as quiet hours and
    nights are, here and on the cards and in Coming up. With one kind chosen, its last week's
    numbers (a night or a day, the time each takes, failures over 30
    days) and, for seek previews, the last 7 nights: quiet hours, when
    previews were made, playback over them, and how many each night made.
  - The data: each kind summed up (what it's doing, its last run, its
    last check that found nothing, its next time); the runs of the last
    30 days, newest first, by kind or failures only, and the files a run
    did and failed; each kind's numbers over 1 to 30 days; the last 24
    hours by half hour; and the queue's running jobs, jobs trying again
    and pauses. Back up now and Update now aren't offered while one waits
    or runs, and stay busy until the card shows it.
- **The dashboard**, over the last 24 hours (by hour), 7 days or 30 days
  (by day): sessions by how they play; the transcoder's video conversions
  against its limit, with the share converted by hardware; what the network
  sent, at home and away (what was relayed comes with pairing), whether
  or not the processor could be read, beside
  **Sending now**: who Bosh is sending to over the last 10 seconds, by
  profile and device or else by address, as Activity shows profiles;
  clients past those Bosh counts apart share one line, and "To N
  clients" counts each of them; the
  processor, the
  computer's and Bosh's; with Live TV (phase 3), its connections in use
  at most, by provider, against each one's limit. What each pairing uses
  comes with pairing (phases 2 and 4), said as to come until then. Each chart has a line saying what
  matters ("Busiest at 9 PM: 8 sessions at once"), a value under the
  pointer or the arrow keys, and Show as a table.
- **History**: plays across the server, newest first, by day: when, the
  title and its picture, who, the device and how it played, how long, and
  whether it finished or where it stopped; filtered by profile, library and
  device, each a list of what's in the history; earlier plays load as
  the list is scrolled. A
  profile deleted takes its history with it. Plays brought from Plex
  ([moving-in.md](moving-in.md#watch-state-and-history)) are finished
  plays on the device Plex named, their kind `plex`, saying "Played on
  Plex" where others say how they played; the Dashboard doesn't count
  them, as this server never streamed them. Plays are kept for a year by
  default, set in Settings → Server → History (3 months, 1 year, 2 years
  or Forever), and the page's foot says how long and links there
  ([ops.md](ops.md#history-and-the-dashboards-numbers)).
- **Live**: the page follows the event stream's activity events, and
  numbers move in place without redrawing what's under the pointer or
  focus. When the stream drops, what's shown stays, under "Live updates
  stopped" with when it was last up to date, and Try now. When
  administration's confirmation lapses (4 hours without using it), the
  page asks for it again in the dialog, then carries on.
- **Phones**: one column; the totals as three short columns; the server
  after the cards; History's rows on three lines. **TV**: the same page at
  the TV's sizes, two cards to a row, reached by the remote, Stop's
  messages chosen from the ready ones without typing.

The routes, all `admin` (confirmed administrators). A tool token with
`activity` reads them, as its maker's profile may see them, with no
addresses, and free space and Tasks' subjects with no paths (a disk is
named by what it holds). Stopping a session takes a confirmed web-client
session or a `manage` token (as Tautulli stops one through the
Plex-compatible API, [plex.md](plex.md)), each seeing only what its
profile may; pausing, Run now and Cancel in the queue take only a
confirmed web-client session:

- `GET /api/v1/activity/sessions`: the sessions the caller may see, each
  with its id; the profile (id, name, picture); the device (name, kind:
  `browser`, `jellyfin`, `cast`, `airplay`, the app and version, who cast
  it); the work (id, kind, title, episode, picture); position, length,
  state and when it started; home or away, the way and the address; the
  decision's method, reasons, `output` and quality ([playback.md](playback.md#asking-to-play));
  the copy (id, a short description, the source: this server's library,
  or a paired server's name); what it sends now (kbps, measured over the
  last 10 seconds); and the transcoder's encoder (`hardware` with its
  name, or `software`). The totals come with the list.
- `GET /api/v1/activity/sessions/count`: how many that list has, by the
  same rule, without reading what each plays: the sidebar's count.
- Events on the stream for administrators: `activity_session` (started,
  changed, ended) with the session, filtered by the same rule, and
  `activity_server` every 10 seconds with the server's numbers now.
- `POST /api/v1/activity/sessions/{id}/stop` with an optional `message`
  (200 characters at most, plain text: never HTML or Markdown, with control
  and direction-override characters taken out; Jellyfin apps get it as a
  message's text only): `204`, or `not_found` for a session the caller
  can't see.
- `GET /api/v1/activity/server`: now and the last hour, a sample every 10
  seconds ([ops.md](ops.md#metrics)).
- `GET /api/v1/activity/dashboard?range=24h|7d|30d`: each chart's series,
  by hour or day.
- `GET /api/v1/activity/history?profile=&library=&device=&after=&limit=`:
  plays, newest first, a listing ([api.md](api.md#listings)), with the
  filters' choices. An episode has its `place`, its season and number in
  its show's own order, which its title's link opens.
- `GET /api/v1/jobs`: running, waiting by class and kind with counts and
  reasons, retrying, and coming up; `GET /api/v1/jobs?kind=` lists a kind's
  jobs in order, and with `&class=` only those waiting in that class (a
  kind may wait in two, each its own row; a class that isn't one is a
  400). Retrying lists failed jobs still in their delay; past it, one
  waits its turn, and both lists say so. A running job has when it
  `started` and the items it has `done` and `failed` so far.
  `POST /api/v1/jobs/kinds/{kind}/pause` and `/resume`;
  `POST /api/v1/jobs/{id}/run-now`; `DELETE /api/v1/jobs/{id}`. Coming
  up's entries say `check: true` for a frequent check for work.
- `GET /api/v1/jobs/kinds`: each kind's `state` (`running`, `paused`,
  `retrying`, `waiting` or `idle`), `last_run`, `last_checked`, `next`
  (when it next does something worth saying) and `next_check`; for Live
  TV's guides, its lineups and libraries' scans, `failing` too: the last run
  of each guide, lineup or location that couldn't be read, the latest first.
  A guide's or a lineup's run has its `connection`, as one that has both is
  one thing that failed. A location's that could be read but for some folders
  says how many can't be now (`failed_now`); one found offline isn't
  there, as Settings → Libraries says that, unless its scan has failed since.
- `GET /api/v1/jobs/runs?kind=&failures=true&after=&limit=`: the runs
  kept, newest first by when they ended, a listing
  ([api.md](api.md#listings)). `failures=true` leaves out runs whose
  failures a later run of the night all named again, reading on past them
  to fill the page: only after many of them in a row is one short, even
  empty, with a `next`. A run has its `job`, `kind`, `class`,
  `subject` (its library and folder, or its connection's name), `started`, `ended`, `outcome` (`finished`, `stopped`,
  `waiting`, `failed`, `gave_up`, `canceled`), `stopped_for`
  (`quiet_hours`, `playback`, `asked`), the items it counted (`done`,
  `failed`, `skipped`), its `summary` and its `error` (why it `failed` or
  `gave_up`; for one `finished`, a fixed key for why its one thing couldn't
  be done, to be put in words, where kept); and, where a later
  run of its job named some of them again the same night (noon to noon),
  how many (`done_again`, `failed_again`).
- `GET /api/v1/jobs/runs/{id}/items`: the files a run named, in its
  order, a page at a time (`limit`, `after`, `next`), of the first 10,000
  done and 500 failed it keeps: `?failed=true` only those that failed,
  `?failed=false` only those done and not named `again`. Each one's `item`, `title`,
  `library` and `path` (null for a file gone since), `error` (a reason
  code, null for one done), whether it was `retried`, whether a later
  run of the night named it `again`, and whether it's `still_failed`: not
  done since, nor gone, so that it's left to try; with `retries`,
  whether its kind tries them again, and `to_try`, how many of the whole
  run's are left to try, some of which may not be possible to try now. `POST /api/v1/jobs/runs/{id}/retry`
  (`?item=` for one) tries its failed files not yet tried again, in
  Waiting: `202` with how many (`retried`, which may be none) and, for
  those it couldn't, how many by `reason` (`not_tried`: `no_transcoder`,
  `offline`, `off`, `unread`, `settled`), `404` for a run gone, `409` for a
  kind that doesn't. For a guide's, a lineup's or a scan's run it reads that
  one again, or answers `settled` if it's been read since or removed. One that isn't tried isn't marked `retried`, and its
  failure stays as it was.
- `GET /api/v1/jobs/stats?days=7`: by kind over 1 to 30 days in the
  server's time zone, the runs and failed runs, items done, failed and
  skipped, `busy_ms`, `per_item_ms`, `checks` (those that found
  nothing), a bucket a day, and `nights` (the last 7, noon to noon) for
  a backlog (seek previews'), its runs asked to run now among them, a run
  still going counted in its night, and a file that several of a night's
  runs named counted once, as the last had it. The failed runs are those
  `failures=true` lists, and one still going once a file of it failed.
- `GET /api/v1/jobs/busy`: the last 24 hours by half hour
  (`half_hours`, on the server's clock, `time_zone`): `busy_minutes`, the
  minutes background work ran, and `playing_minutes`, the minutes
  something played, 30 at most each.
- `POST /api/v1/live/guides/refresh` refreshes every guide, as each
  one's Refresh does, and reads each lineup that couldn't be read, and
  `POST /api/v1/server/backups` adds nothing while a backup asked for is
  being made: both `202`.

## When things go wrong

- **The server out of reach**: the server bar retries while the client
  checks the connection. A confirmed outage opens [offline Downloads](#the-installed-app).
- **A change that can't be sent**: made with no connection, or with the
  server out of reach, it fails at once. That's said by the control, what was
  shown ahead of the answer goes back to what's saved, and nothing is sent later by
  itself. That's the default (`web/src/queries.ts`); one that waits for the
  network says so there, with why. Only setup's own progress does: it's shown at once,
  and sent once there's a connection. What [downloads](#offline-downloads) keep to send
  later isn't one of these.
- **A press that reads something first** (Play on a card, a collection or a
  playlist, and why a title can't play) fails at once in the same way, and asks again when
  pressed again. What a page reads by itself waits for a connection.
- **Changed again before it's answered**: a list reordered, or the queue's
  Autoplay, shows the latest change. Where that fails too, it goes back to what the
  server last said, by its last answer, not to an earlier change that failed.
- **Errors** show the server's `message`, in the person's language, never
  a raw code; what can be retried has a button.
  For administrators, an error of the server's own (a 5xx) has **See it
  in the log**, which opens that request's lines in Settings → Logs.
- **Signed out elsewhere** (a password change, an administrator):
  back to the sign-in page at once, saying why, from a film or a channel
  playing too.
- **A newer server**: when the server's version changes while the page is
  open, a note offers to reload.
- **An unavailable work**: Play can't start; the page says why (with the
  location and since when, for administrators): its files are in a
  folder that's offline, or missing from one that's there (a location
  holding its missing files; others are hidden), that nothing was
  removed, and offers Try again; administrators also have **Forget
  files…**, when one of its files can be forgotten, which forgets its
  files that can't play (a show's episodes' too) once asked ("Forget
  the missing file?", "Forget 3 unreachable files?"; the dialog's text
  names the title and says whether it stays), and More has **Forget
  files…** whenever one of its files can't. The playback line says a copy
  is missing rather than offline.
- **An empty server**: Home says there's nothing to watch yet, and offers
  administrators Add a library.

## Accessibility

- WCAG 2.2 AA: everything works by keyboard, with visible focus (a
  "Skip to content" link first, and `/` to search); screen
  readers get names, roles and live regions for changes (a step in
  quality, an error, progress); colors meet contrast; motion follows
  "reduce motion".
- The player's controls are buttons with names, its progress is a slider,
  and captions are always reachable.
- Checked with axe in the browser journeys and the end-to-end tests
  ([Testing](#testing)), and by hand with VoiceOver and NVDA before each
  release.

## Languages

- American English until version 1, then the languages chosen for its
  release (GEN-4), in i18next's catalogs, with no words written into the
  code; the checks fail on a missing key.
- The catalogs are `web/src/locales/<language>/<area>.json`, a namespace
  for each area (`common`, `ui`, `shell`, `browse`, `home`, `library`,
  `search`, `person`, `work`, `player`, `remote`, `settings`, `setup`,
  `signin`, and the rest), set up in `web/src/i18n.ts`. A key says what
  its words are for (`settings:libraries.scanNow`); plurals are i18next's
  `_one` and `_other`, with the number put in formatted. Words around a
  link, a name or code are one entry, shown with `Trans`, whose tags are
  only the components the code gives it; a name from people or the
  server goes in as a component's own text, never into the entry's
  string, so it's always shown as text. So does a command, an option, a
  setting or a path (`--listen 0.0.0.0:2674`, `network_mode: host`):
  it's the same in every language, so it's the code's, never an entry's.
- A word changes case only where its language's entry says so
  (`Show {{label, lowercase}}`); a sentence about one of a few things (a
  work's field saved, a subtitle color) is an entry of its own for each.
- Whose something is goes through one formatter in English's entries:
  `{{name, possessive}} limits` is "Priya's limits", and "Kids' limits"
  for a name ending in s. `possessive(mark: ’)` takes the apostrophe the
  entry's others are, and `possessiveEnding` gives the ending alone, after
  a name in markup of its own. The server's catalogs have `possessive`
  too, and both tests read one list of names
  (`crates/i18n/tests/possessives.json`). Another language's entries don't
  ask for it: they word it their own way.
- Countries within a sentence about a limit ("PG in the UK") are the
  server's words, read from its catalog as the client is built
  (`limits.sees.in` in `crates/i18n/locales/en.json`), so the limits
  editor and What … sees name them alike. One with no words there goes by
  its code.
- Words used only on pages loaded on demand come with those pages.
  `withWords` fetches the areas listed in [`LATER`](../web/src/i18n.ts)
  alongside the code that uses them. Words needed earlier (the play
  buttons, the Settings menu, the first account's form) are in
  `locales/<language>/early/<area>.json`, built in, in the same
  namespace.
- The checks: `tsc` fails on a key English lacks (`i18next.d.ts`); the
  tests fail on a key made as the page runs that English lacks, on a key
  nothing uses, on a plural without its pair, on a command or setting in
  an entry, on later words the first load's code asks for, and on a page
  loaded on demand that doesn't fetch the areas it shows
  (`i18n.test.tsx`, reading the code from disk); and
  `bun run check`'s lint (`web/eslint/no-literal-words.js`) fails on
  words in JSX, in an attribute or prop people read (labels, titles, alt
  text, placeholders, hints), and on a string that reads as a sentence
  anywhere else. It can't see words a template starts with a value
  (`` `${name} is away` ``) or a lowercase phrase on its own; those the
  review catches. A deliberate exception says why
  (`eslint-disable-next-line bosh/no-literal-words -- encoders' names`).
- The languages the client ships are one list (`LANGUAGES`, `i18n.ts`);
  adding a language there, with its catalogs, is all it takes for it to
  be offered.
- The language shown is chosen in one place (`shownLanguage`, set by
  `setLanguage` as someone signs in, and again on signing out), of those
  the client ships: the profile's own language (Account → Profile → Your
  language; the server's where it chose none); else the one it chose to
  be shown in where Bosh isn't in its own (Show Bosh in, stored as the
  profile's `interface_language`); else the first of the browser's
  languages; else English. Before anyone signs in, the browser's, then
  English. The server answers a request with a session in the same order
  ([api.md](api.md#languages)). The pages behind sign-in wait for it rather than drawing
  in the one before, and a component reads words with
  `useTranslation`'s `t`, so it redraws when the language changes. Dates,
  numbers and durations go through it, never the browser's default, and every
  request asks the server for it (`Accept-Language`). The event stream
  and the remote's socket can't set that header, so they have the
  browser's own.
- Words the server sends (row titles, filter names, reasons, errors) come
  in the request's language already, and are shown as they come. A change
  of language asks for every answer again, so those words follow it. A
  sentence kept in a page's state (a notice, what became of Play) keeps
  what happened and is worded as it's drawn, so it follows too; a reason
  the server gave within it stays as it came. The
  client matches only the reasons it treats differently, by their exact
  id (a play problem's `details.why`: `offline`, `transcoder_down`). The
  reasons an integration gives (TMDB's key refused, missing, or out of
  reach) are worded in the web's catalog until the server words them
  itself (issue #125).
- Titles, summaries and names can be in any language before the interface
  is: the server's language for details, or a file's own title. The
  server says which language each came in; the client marks the text
  with it (`lang`), sets a summary's direction from its text
  (`dir="auto"`), and isolates a title wherever it's placed, inside a
  sentence too (`<bdi>`). Where a name is cut to fit, one written right to
  left loses its end, never its beginning
  ([Long names](../DESIGN.md#long-names)). The faces for each writing system are in
  [DESIGN.md](../DESIGN.md#other-writing-systems).

## Browsers and devices

- **Supported**: the last two versions of Chrome, Edge, Firefox and
  Safari on computers; Safari on iPhone and iPad; Chrome on Android.
- **Not aimed at**: game consoles, and TVs that have Jellyfin's apps
  ([jellyfin.md](jellyfin.md)). Samsung's and LG's built-in browsers,
  the stopgap until their native apps in phase 6b, get a layout that fits
  the screen and works with the remote's arrows, but no tuning beyond
  that. They haven't been checked by hand on a TV, and no [hand
  check](hand-checks.md) covers them. Up from the top of the page reaches
  the top bar. Skip to content stays in the keyboard Tab order, outside
  directional navigation.
- **Sidebar**: with a remote, desktop arrows or a controller, opening a
  destination keeps focus on its sidebar link. Up and Down continue through
  the menu, and Right moves into the page: to the control the sidebar
  was reached from, else the list of areas beside the page, else where
  the page starts. Down from the top bar beside such a list lands on the
  area you're in (on the server's bar under it first, while one shows: a
  newer version, or the server out of reach).
- **Settings and Account** (their list of areas beside the page): the
  list is a part of its own, as the sidebar is. On a TV it stays put as
  the page scrolls, reaches from the top bar (or a notice at the page's
  top) to the screen's foot and scrolls on its own, no further than shows
  the link with focus and some of the next; a group's first link shows the
  group's name, and the last one the list's end. Once focus leaves it, it
  shows the link of the area you're in. It keeps its place from one area
  to the next. Elsewhere a controller scrolls the page to the link.
  Choosing an area keeps focus on its link; Up and Down stay in the list; Right goes to the
  control Left came from, else the page's first (the current tab, where
  tabs come first); Left from the page
  lands on the current area, and Left from the list on the sidebar.
  The areas' forms, Activity's Tasks (its other tabs go by distance) and
  every dialog move by rows: Up and Down to the
  row above or below, Left and Right along it and no further, so no
  control depends on distances to be reached. Left and Right never land
  in the top bar, nor on a part of the page out of sight. A question over
  a dialog (Discard changes?) moves among its own buttons. Left and Right
  along choices side by side choose as they go, and at the ends leave or
  stay as from any control, in a form or not. Past a
  dialog's first or last row, Up and Down scroll it while there's more
  of it to read. From the page's heading (where focus goes when what it
  was on is gone), Left and Right find where the page starts. With a
  remote, OK ticks a checkbox and chooses a radio.
  A page with the list opens on its area's link, not in its first field;
  one that scrolls itself to a section (Appearance) opens on what shows
  there, following the page's scroll until the first key, click, wheel
  or touch, for 10 s at most (on a TV, once the page's heading is out of
  sight, as the link stays in it). Logs opens on its link too, its newest
  line in view. On a small TV (960×540) the lines reach below the
  screen's foot: the newest rests above it, whole or from its start, until
  focus is in the lines and the page scrolls to them. Out of them the page
  goes back to its top. Down into the lines lands on the newest
  while they're followed, and moving up through them stops that.
  A card whose controls sit at different heights is marked as one row
  (`data-nav-row`); a part with columns of its own (a profile's limits)
  keeps the distance rules (`data-nav-rows="off"`).
  A tab or a choice that is still there once the address changed keeps
  focus. A focused control that disables itself while saving takes focus
  back when it can; after 0.7 s still disabled, the nearest control does.
- **Directional focus recovery** waits for history restoration and for the
  page to finish loading. Opening a title with a controller starts on Play or
  Resume even with TV mode off. If a focused action disappears, such as
  Try again after a successful retry, use the page's preferred action or
  another available control. With no page action, use the current visible
  sidebar link, then a top bar control if the sidebar is hidden. Left can
  reach the sidebar during loading. A late response leaves a choice the
  viewer has already made alone. An open dialog keeps focus inside it.
  Where a question's button goes once its yes has been acted on (Forget,
  Take away), focus moves to the control nearest it, with a keyboard too.
  A menu opened by its trigger (How it plays, More) is brought into sight
  whole, below the top bar and clear of search, no taller than the room
  there; its choices keep their height and scroll within it, and moving
  focus among them doesn't scroll the page. It moves clear of the server bar if that comes
  down while it's open. A page that ends above the menu's end is longer
  until the menu closes.
  Dismissing a program returns focus to the guide cell that opened it.
  If that cell's row was scrolled out of those drawn, it's drawn again; if
  the row is gone, as when the last favorite's star is taken away, focus
  goes to the last row left in its section.
- **Where a page starts** is marked on the page (`data-page-start`; the
  rules are in `web/src/navigation/start.ts`), not listed by page name.
  The page scrolls no further than shows that control and its ring. One
  exception: a link back that would be cut by the top bar goes under it
  whole, if the start stays in sight.
- **While a page has nothing to focus yet**, focus waits in the sidebar or
  the top bar. From the top bar the page takes it once it has something,
  unless focus moved meanwhile. The next page takes it from either, unless
  a key, a click or a scroll came first.
- **Past a page's last control**, Down scrolls a step while anything
  written or drawn is still out of sight, then does nothing. Up comes back
  to that control before moving on. From the sidebar or a list of areas
  nothing scrolls; from the top bar a page with nothing to focus does.
  The player's help and its details panel, which takes focus as it opens,
  are read the same way. Down from an open disclosure goes to the controls it
  opened, or scrolls to the end of what it opened, before passing it.
- **Fields on a TV**: the arrows leave a date or a time until OK starts
  editing it. Then all four are for its parts, until OK again or until
  focus leaves. A controller's A and directions do the same; the client steps
  the parts itself, as browsers ignore made-up keys, and marks the one it's on
  (`web/src/navigation/dateParts.ts`). In Firefox they go in the order the
  language writes them, and the mark stays on its first part. A text box of several lines keeps Up and Down between its
  lines and gives them up on its first and last. An arrow that selects
  text, with Shift, never leaves the field.
- **The dialog or menu opened last** has the arrows and Back, wherever it
  is in the page. Back closes an open folder picker before it leaves
  the page.
- **Right to left**, the sidebar is at the right: Right leads to it, and
  shelves, tabs and the carousel turn round with it. The guide still runs
  left to right, so Left from a channel is what leads out of it.
- **A focus ring** is whole wherever its control is: inside the rows of a
  list that scrolls, and along the edge of the guide for a program that
  runs past it, on a desktop too. In a zoomed or short window, which can end
  above the guide's foot, the page scrolls no further than shows the row with
  focus whole, above a phone's bottom bar too, and the rows move clear of a
  small player over it, as far as the guide's times let them. At every width, what
  Tab moves to, and what a dialog gives focus back to, stops clear of the bars
  over the page, and of the small player. What's clicked or tapped stays under
  the pointer, in a wider window than a phone's a click never moves the page,
  and Back returns to where it was scrolled. While the
  arrows or a controller move focus, the title under a pointer left resting
  isn't underlined, until the pointer moves or Tab is pressed.
- **Shelves** suspend scroll snapping while focused in every layout.
  Horizontal directions reveal the selected card immediately. When a
  shelf changes width, keep the focused card in view. An unavailable card
  is a stop too, so its Remove can be reached.
- **A library's tools** (`data-nav-toolbar`): Left and Right move along
  the row, such as Filters and Scan now, however far apart they are, and
  a desktop's pass Sort, which would keep them. Down from the tabs goes to
  Sort, though a desktop's goes to New collection in Collections.
- **Poster grids** keep horizontal moves on the current row. Up and Down
  visit the adjacent row before leaving the grid, including a short last
  row before Show more. Left at the edge can return to the sidebar.
- **Desktop arrows** work automatically from 681px on media browsing pages.
  Desktop opens without a directional focus ring. Moving or clicking the
  pointer hides it. The ring stays visible when rows scroll under a stationary
  pointer. The first unmodified arrow starts from a focused control.
  With no control focused it restores the previous stop if still visible on
  this page, otherwise it focuses the first action. Subsequent arrows use
  the remote's directional navigation. TV and controller focus stays visible
  even when the browser last received pointer input. In desktop layout
  the first controller press after pointer movement resumes the same
  visible stop as a keyboard arrow, without activating it.
  Enter activates the focused item. Opening a title this way focuses Play or
  Resume. Pointer use or Tab ends directional navigation.
  In a single-line text field reached by keyboard or controller arrows,
  Up and Down move focus. Left leaves at the beginning and Right at the end. Down from Search
  returns to the last focused result, skipping the filters. A new query,
  changed filter or missing result starts at the first result. With selected
  text, open suggestions, composition or a modifier key, preserve native
  editing. Mouse movement alone preserves how the field was entered.
  Fields reached by click, Tab or `/` keep their arrows. Keep the desktop
  layout, normal Tab order, Escape behavior and existing keys for fields,
  forms, selection controls, scrolling text, the guide and playback.
  When entered by arrow, Up from the first guide channel returns to the
  toolbar. In a program dialog arrows move from its heading to its actions
  and stay in the dialog.
- **TV mode** in the user menu switches layouts in place from 681px up.
  **Exit TV mode** is available at any width. Return focus to the profile
  button. A choice applies across profiles in this browser and overrides
  automatic detection. `?tv` and `?tv=0` override it for one tab until
  the next menu choice. Neither layout change requests fullscreen.
  OK on a single-choice dropdown opens a list at the current choice.
  Up and Down skip disabled and hidden choices. OK applies once and
  Back or Escape cancels. Either returns focus to the field. The same
  applies to a controller's A and B, whose Left and Right pass over a
  dropdown without changing it. Desktop selects keep native behavior.
- **A game controller** works in any supported browser, read with the
  Gamepad API's standard layout only while one is connected and the tab
  shows; another layout (a wheel's, a flight stick's) is left alone.
  Connecting a controller, loading the page with one attached, or returning
  to the tab leaves the layout and focus unchanged. The first mapped button
  press or left-stick movement past the deadzone turns TV mode on for the
  tab unless the user menu or `?tv=0` turned it off. With it off, the
  controller still gets a shelf's room at its ends (no more than the page's
  edge) and, where there's a pointer to hover with, Continue Watching's
  Remove on the focused card alone; nothing on the page moves. While browsing with
  nothing selected, the first direction or A highlights the first action.
  The D-pad and the left stick are the remote's arrows, repeating
  when held (after 0.4 s, then every 0.12 s); A is OK, B is Back. In the
  player, A plays and pauses with nothing focused, LB and RB go back and
  forward 10 seconds, LT and RT go to the previous and next item, Y skips
  an intro, and Start shows the controls; in the live player, LT and RT
  change channel. Ignore inputs already held when polling starts
  or another controller connects until released
  ([DESIGN.md](../DESIGN.md#focus-and-keyboard)).
- **A second quick press** after one that took its own button from the page
  (a row's × or trash can, a dialog's button) is ignored for 200 ms, on what
  the page moved focus to or what's now under the pointer, and so is a key
  still held
  (`web/src/pressedTwice.ts`,
  [DESIGN.md](../DESIGN.md#focus-and-keyboard)).
- What a browser plays differs (HEVC, HDR, Dolby Vision, audio passthrough
  are rare in browsers); the device profile and the server's decision
  handle it, so the web client keeps no list of "good" browsers beyond
  its corrections.

## Performance

- The first screen should be interactive within 2 seconds on a mid-range
  phone over a home network. [CI](practices.md#ci) enforces the initial
  JavaScript budget of 250 KB (250,000 bytes), in the builds Node and Bun
  make. It counts each script and script preload in the built page once,
  including module preloads, using the Brotli file where available and the
  original otherwise. Home must not request any other script before its
  first title and the user menu button show. CI checks this both with
  and without permission to download. It also measures how soon
  Home responds to a tap in Chromium with local data. Checking the phone
  target takes a real device and network.
- Home asks for its rows and libraries together before the top bar
  checks for notifications. The shell shares one server request when
  it checks the version and the connection together. The client loads sign-in and profile
  pages, libraries, search, title and person pages, lists, requests,
  Downloads, the player, Live TV and administration on demand. Home's
  shelves leave the virtualizer out. The first page that uses it, such as
  a library or My List, loads it alongside the page's own script.
  The worker keeps those files too, so Downloads and the player can open offline.
  A failed page load offers Reload, still needed where a newer server
  no longer has the file. The shell stays available to open
  another page. Going to another page and back, or opening the menu or
  player again, asks again for the files that didn't come
  (`web/src/onDemand.tsx`), scripts and styles that parts share among them
  (`web/src/preload.ts`, in place of the build tool's own helper, which
  asks for each only once). A player that didn't load closes as its
  address is left, or at once where it's small. The planned music bar also loads on demand.
- Posters at the size shown, from the server's fixed widths
  ([api.md](api.md#media-addresses)), lazily, with their dominant color
  first.
- Home's carousel shows its slide's backdrop first; once that has come
  (or failed, or the slide has none), every other slide's is fetched
  quietly, one at a time from the shown one on, at the size the slide will
  ask for, and each new arrival's once, so moving doesn't wait for one.
  All wait while a slide moved to brings its own; one that takes more than
  10 seconds, shown or ahead, is waited for no longer, and one ahead is let
  go, as is one whose slide leaves while it's coming, and the one coming
  when Home is left.
- The client's files come compressed (brotli or gzip) and are kept by the
  browser: the page is asked about each time, the rest kept a year
  ([ops.md](ops.md#the-web-client)).

### Caching

- What the server said is current for a minute: a page shown again within
  it shows what it had without asking. A return to the window asks again
  for what's older (TanStack Query's `staleTime` and
  `refetchOnWindowFocus`, `web/src/queries.ts`).
- The event stream asks again at once for what changes meanwhile: a scan's
  finds, a library or its works changed, watched marks and places, My
  List, ratings, box sets, recordings, the move from Plex
  ([Shape](#shape)); each change also asks again for the lists that show
  it (a library's home and grid, collections, playlists, box sets, search,
  related titles, people's pages, and its folders and files with problems
  in Settings). A change to My
  List is put right into a library's grid where the card shows, rather
  than asking again for its pages, which may be many; and into the answer
  of a refresh or a next page on its way, which may be from before it.
- What changes while a page's first answer is on its way, the page's
  language among it, is asked for once more when that answer comes, since
  it may be from before the change. The page shows the first answer
  meanwhile, so a busy server doesn't keep it loading.
- What must stay live is asked for on every visit, as before: who's
  signed in, the server, Activity (now playing, tasks), Live TV, a scan's
  status, the move from Plex, settings and administration, the account.

### Two tabs, one session

A browser's tabs share one session, so a switch of profile in one is a
switch in all of them ([accounts.md](accounts.md#switching-profile)).

- **Each request names its profile**
  ([api.md](api.md#the-profile-a-request-is-for)): the one it was begun
  for, not the one the page has when it's sent. A change is begun when the
  person makes it, however long it then waits: behind another change, for
  the network, for the password to be confirmed, or on an Undo.
- **Refused** (`profile_switched`), the page asks who's signed in, once
  for all that were refused together, and takes the new profile up as it
  does when it hears of the switch on the event stream or the remote
  control's socket: what plays stops, and all it held of the profile
  before is forgotten.
  - **What was read** is dropped, never kept or shown. So is an answer to
    the profile before that comes after the page has moved on.
  - **A change** is dropped, never sent as the next profile's: a list's
    edits, the next episode, a profile's settings, Home's Undo, a backup
    being uploaded. The rest of a change made of several requests
    (`inTurn` in `web/src/askedAs.ts`) isn't sent either, though the
    browser asked the person something meanwhile (a passkey, whether to
    allow notifications: they stay as they were). What the page showed
    ahead of the answer isn't put back over the next profile's.
  - **It's said**, at the top of the page, once however many drop
    together: "Bosh switched to another profile in another tab, so this
    wasn't saved." (`web/src/shell/Dropped.tsx`). It's the page's notice
    for a problem, heard by a screen reader, and names neither the
    profiles nor the change. It goes with the next page opened, or setup's next
    step: in setup, a step says it first. Said too
    of what wasn't sent yet: the collection editor's changes, a dialog's,
    a removal with Undo still offered, the rest of a change stopped
    between two of its requests, a change the server refused for a reason
    of its own that came after the switch. Not said of what's read, of a
    change made whole before the switch, though its answer came after, or
    of what the page sends by itself (where a film got to, a device's
    check-in, a Plex server chosen again after a restart).
  - **The question for the password** ([accounts.md](accounts.md#confirming-for-administration))
    closes with the profile it was asked of, and what was typed goes. What
    waited on it is dropped. Focus goes to the page.
  - Where the session turns out to be on the page's own profile after all
    (switched there and back), what was read is asked for again, three
    times at most, and a change is refused.
- **A page starts afresh** for the new profile: what it said to the one
  before, or offered to undo, goes with them. So does what a
  device answered the last one's command: the cast menu closes. The
  player closes too, and gives way to Home. A film or channel just asked
  for doesn't start for the new one either.
- **A player's address is one profile's** (`web/src/player/whose.ts`): a
  film's, a channel's or a kept download's opens for the profile it was
  opened for. Another profile's, come back to with Back or Forward or
  loaded again after a switch here or in another tab, plays and shows
  nothing and goes Home. Their own opens as before, also once they're back
  from another profile. Which is whose goes by the entry in the tab's
  history, so the same title opened by a link or a bookmark opens for
  whoever is there. The tab remembers the newest 200, by profile and
  without what they play, past a reload; where the browser keeps nothing,
  until one.
- **Switched here with a change of one request still on its way**, the
  switch doesn't wait. The change is the profile's before. If it then
  fails, the page says so in the words for a change left behind, once,
  and never sends it again. Nothing is said if it's saved, or what it
  changed is gone (`404`).
- **A page opened at one of its sections** (`#quiet-hours`) stays at the
  top while it says there that a change wasn't saved.
- **Switched here partway through a change** of several requests, the
  switch waits, as the page's profile, until all of it is done, and isn't
  made if it fails, which it says. After 10 seconds:
  - The collection editor's change stops the switch: "Can't reach the
    server. Check that it's running, then try again." Asked for again, the
    switch isn't held.
  - Any other (`savedBeforeSwitching` in `web/src/askedAs.ts`) is left
    behind: one of several steps (`inTurn`: labels, a queue, a playlist,
    recordings, a season's downloads, a Radarr or Sonarr and its
    libraries), and changes sent in turn, one after another (settings with
    a `scope`, the rows of Home and libraries, Continue Watching, My List,
    a rating, pinned channel groups). The switch is made, and the page
    says "You switched profile before this was done, so some of it wasn't
    saved.", as for one another tab dropped: at once while some of it is
    still to be sent, else once the last is refused. A switch that's
    refused (a wrong PIN) leaves nothing behind.
  - A switch another tab makes meanwhile stops this one: the page is that
    profile's by then, and what was dropped is said. What an earlier one
    dropped doesn't.
  - Each request keeps the profile that made the change, a child's too on
    the way to a grown-up's profile, and the page names nobody. A switch
    made in another tab doesn't wait: the page only hears of it afterward.
- **Switched here**, downloads removed on Other devices with Undo still
  offered are removed by the switch itself, as the profile before
  (`removed`, and `canceled` for those still on their way, [accounts.md](accounts.md#switching-profile)). A switch
  that's refused (a wrong PIN) removes none, and Undo stays. Until it's
  answered, Remove, Cancel, Clear and Undo there do nothing and say
  nothing; if the answer is lost, until the page knows who's signed in.
  Another switch made before then, and refused, doesn't change that: the
  server is asked who's signed in again. So it is when the profile the page
  has is chosen in "Who's watching?" before then: it goes in as it was,
  switches back if the other switch was made, and with no answer stays and
  says so.
  Switched in another tab, they aren't removed, and that's said.
- **Played offline** stays with the profile that watched it: refused, it's
  kept here and sent at that profile's next check-in
  ([Offline downloads](#offline-downloads)). So is a download removed
  here that the server hasn't heard of.
- **Named by none**: who's signed in and the server's own address
  (`/me`, `/server`), which is how a page hears of the switch; signing in
  and out, setting up and switching; and what the browser fetches by
  itself from an address with a key of its own (pictures, streams,
  subtitles, downloads).

### Kept screens

- The browsing screens a profile last saw (Home, the libraries, a
  library's home and grid, a title with its seasons, a person, My List,
  collections, box sets, playlists) are kept in the browser's local
  storage, so opening Bosh again, or reloading, shows them at once and
  asks for each afresh as it shows. A library's grid is kept to its first
  page. Up to 1.5 million characters of answers are kept, newest first.
  If one won't fit, a smaller, older one still can. Fetching a title
  ahead doesn't trigger a save until the profile opens it.
- When a screen is asked for again and the server fails (5xx) or doesn't
  answer, its last good answer stays kept, as old as it was. When the server
  refuses (4xx), as for a title removed or hidden from the profile, the
  screen is dropped from what's kept within a few seconds, and stays out
  until it's asked for and answered again. A list whose next page is refused
  only because its place is gone (`400`), as when the order changed, stays
  kept.
- Kept for one profile of one account at a time, and brought back only
  once the server has said who's signed in (`/me`): never before, never
  to another profile or account. Signing out, switching profile (here or
  in another tab), a session that ends (`401`) or an account removed
  forgets them, as does a password that must change first.
- Kept under the limits they were seen by: `/me` carries a fingerprint of
  what the profile's limits let it see (`profile.limits`; its libraries,
  ages and labels, within its main profile's), and it's part of whose they
  are. Limits changed since, its own or its main profile's, and nothing
  kept is shown, not even for a moment: it's forgotten when Bosh next
  opens. An open page is told at once (`profile_changed` with
  `"limits": true`), asks `/me` again, and forgets what it kept and what
  it holds in memory alike, asking each screen afresh. Without the
  fingerprint nothing is kept.
- Never kept: who's signed in, sessions, tokens, PINs, settings,
  administration, Activity, Live TV, or anything outside the screens
  above. Answers asked as the profile before a switch aren't kept as the
  new one's ([Two tabs, one session](#two-tabs-one-session)).
- Kept with the client's build (its entry script's content-named
  address): a new build never reads what an older one kept. Kept three
  days unseen.
- Where the browser keeps nothing (a private window, storage turned off,
  full), nothing is kept and pages ask as before.

### Fetching ahead

- A title's details are asked for once its card has been pointed at for
  0.15 s, or focused by keyboard or remote and left there 0.3 s; one wait
  at a time, so moving across a grid or holding an arrow down asks for
  nothing until it stops. A touch opens the title at once, so nothing is
  fetched ahead for it; nor while the browser asks to save data or is
  offline.
- Pointing at or focusing a link in the shell for the same time loads
  the destination page's code and words. A title's card fetches these
  alongside its details. Focusing the search field loads the search page.
  A title's page loads the player's code once the browser is idle.
  On a device that keeps downloads, every tab loads Downloads ahead in
  case the connection drops, whichever worker controls it: the first
  worker doesn't control the tab that installed it, and after an update
  the old build's worker stays until the next opening, without the new
  build's files. Where the worker has them, this reads its cache. On Home
  this waits until the page or its error shows and the browser is idle.
  The worker asks for the Downloads scripts first as it keeps the build,
  so the browser can have them cached even before that idle time.
  A first visit still needs a connection until those files arrive.
  The client skips all of this while the browser asks to save data or
  is offline.

## Security

- Signed in by an HTTP-only, `SameSite` cookie; no token in local storage
  or the page; changes carry `X-Requested-With`
  ([api.md](api.md#signing-in)).
- A strict Content Security Policy: no inline scripts, scripts, styles
  and workers only from the server, media and pictures from the server and
  keyed addresses.
- Text from outside (titles, summaries, owners' metadata, subtitles) is
  shown as text, never as HTML.
- Secrets are never shown: a connection's settings say a secret is set and
  offer to replace it.

## Testing

- **Unit**: Vitest with Testing Library for components and rules (the
  device profile's corrections, the player's reports, the rule builder).
- **Browser journeys**: Playwright in Chromium and WebKit against the
  built client and the demo's data (`site/capture/navigation.mjs`), in
  CI with the web checks: arrows, a controller and Tab through shelves,
  the guide (zoomed, and under a small player, too), search, dropdowns, a large library, the player's queue,
  settings and offline Downloads. Each journey ends with axe's WCAG A
  and AA rules on the state it reached, and with those for names that
  hold the words shown and for target sizes. What fails one of those two
  while partly out of sight is looked at again in the middle of the page.
- The [library grid benchmark](../bench-results/2026-12-27-grid.md) measures scrolling, image decoding
  and memory across repeated visits to titles in the production client. It uses Chromium with a slower
  CPU to emulate phone and TV layouts and checks paging, focus and scroll restoration on Back.
  Real devices still need hand checks.
- **Playback timings**: the local [first-frame benchmark](../bench-results/README.md#playback-to-first-frame)
  drives the production client in Chromium against a temporary server with synthetic movies and live feeds.
- **End to end** (not built yet): Playwright in Chrome, Firefox and WebKit, against a real
  server started with a fixture library of short test videos, in CI on
  every change: setup, signing in (password, two-step, and a passkey with a virtual
  authenticator), browsing, playing direct and converted, a step
  down in Automatic with the network slowed, subtitles, Live TV against
  the fakes ([live.md](live.md#testing)), a move from Plex against saved
  answers, and the axe checks.
- **By hand** before each release: Safari on a Mac, iPhone and iPad, and
  the screen readers.

## Open questions

None. The visual design is in [DESIGN.md](../DESIGN.md), from the
mockup in `mockups/web/`; this spec says what the client does, and that
document how it looks and behaves.
