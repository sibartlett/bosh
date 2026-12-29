# Moonbase on Jellyfin 12.4

**Keep discovery unavailable.** See the [combined client results](moonbase-compatibility.md)
for the outstanding release dependencies.
A settings-only server has no safe positive Ping for Moonfin 3.2.0. Even with push
off and no optional features advertised, the client offers My Rating and expects
personal collection order. A successful first settings read can also turn sync
on and send local API keys. Bosh currently answers `GET /Moonfin/Ping` with 404.
The released app can still pair and browse.

This extends the [JF18 experiment](https://github.com/sibartlett/bosh/issues/1128),
separate from the [standard comparison](jellyfin-comparison.md) and
[regular client checks](jellyfin-clients.md).
The [profile rules](../specs/jellyfin.md#profiles-and-users) and
[access exceptions](jellyfin-comparison.md#differences-to-preserve-or-revisit)
still apply.

## Direct settings on Bosh

[JF19](https://github.com/sibartlett/bosh/issues/1129) adds the
[settings routes](../specs/jellyfin.md#moonbase-settings) behind the existing
Jellyfin sign-in. The [router and capability list](../crates/jellyfin/src/moonbase.rs)
keep discovery closed for every client, including unknown versions. There is
no production override. The direct routes accept only Boolean
`use24HourClock` and `autoplayNextEpisode`. Other selections stay local.
The [database](../crates/db/migrations/20270705000000_accounts_moonbase.sql)
has one row per Bosh profile with a server timestamp and eight nullable
switches. It has no column for an uploaded document or a client ID.

Differences from the plugin below apply even to the owner.

- A missing or invalid token gives 401 on Defaults and Settings. Ping and
  absent feature routes give 404, including writes to unimplemented
  Moonfin paths that previously gave 405. There is no administrator API. Bosh has
  no device defaults, administrator defaults or sync switch. The disabled
  plugin fixture exercises 503 and the policy test checks Bosh's refusal
  and explicit false flags, including push.
- Use the camelCase JSON names in the table. The 256 KiB limit applies
  before parsing, including discarded fields. Use schema 2 or leave the
  version out. Bosh rejects malformed, mistyped and unsupported-only
  saves, including an empty replacement. Use DELETE to reset. There is no
  migration from version 1. A device without any applicable switch gives
  404 even if another device has settings. The server reports
  `lastUpdatedBy` as `unknown` and leaves the reset message empty.
- A stream sends only invalidations, including on reset. Slow readers get
  one outstanding update. Re-read on reconnect. Signing out, revoking the
  token or changing the password from a different session ends delivery,
  including an update waiting to be read. An app can keep multiple users
  signed in. Reusing a device name never transfers access to another user.
- The Bosh browser checks use separate contexts. The
  released app gets the real 404, pairs and browses without sync. In another context,
  **Controlled Bosh Web** substitutes an authenticated positive discovery
  response in the browser only. A second device has saved the two switches
  for Viewer. The fixture seeds disposable markers in that profile's local
  preferences and blocks all settings uploads from the browser. It checks
  the two local values and both markers after the desktop pull, then
  changes the clock on the second device and checks them again after
  the browser receives an event and pulls the new override. Clearing the
  override on the second device restores the inherited clock in Web.
  The direct fixture separately submits synthetic secret fields and checks
  that the plugin returns them and Bosh omits them. Never run the
  discovery control against a personal profile or a remote server.

Two clean JF19 runs passed on all five servers with Moonfin Web 3.2.0.
On Bosh only the controlled browser opened a settings stream. Both markers
survived both pulls. The separate direct request's marker was absent from
Bosh's database and logs after shutdown. Logout and a password change each
closed an open stream before the next change. The Rust tests also replace
an app password's token while keeping its session ID. The old token
can neither finish a pending save nor receive the new token's changes.

From the repository root run `cargo test -p jellyfin moonbase`,
`python3 -m unittest discover -s tools/jellyfin` and
`python3 tools/jellyfin/compare.py --routes`. The inventory checks 14
explicit Moonbase registrations separately, with HEAD supplied by GET.
The standard inventory stays at 169 operations on 132 paths. Run
`python3 tools/jellyfin/compare.py` for two clean passes over all 1,560
standard cases. Run the browser command below separately.

## Personal ratings and collection order

[JF20](https://github.com/sibartlett/bosh/issues/1130) adds [three direct
methods](../specs/jellyfin.md#moonbase-ratings-and-collection-order). Ping
still gives 404. The [paired checks](../tools/jellyfin/moonbase_ratings_order.py)
run on the plugin with defaults and on Bosh. Plain Jellyfin still gets the
absence checks. Standard Jellyfin routes and expectations stay separate.

| Direct request | Moonbase 3.2.0.0 | Bosh |
|---|---|---|
| Like Alpha, change to dislike, revoke Movies, restore access and clear | Mine goes from 10 to 1, hides the entry, restores it, then omits it | Same |
| Read a missing collection, then save a real title there | 200 with an empty array, then 204 | Both 404 |
| Save a malformed ID, blanks with duplicates or an unknown ID | 204, keeps malformed and unknown IDs, drops blanks and duplicates | 400 for malformed, blank or duplicate IDs, 404 for nonmembers. No partial change. |
| Remove Beta after saving Beta first | Still returns Beta | Omits Beta |
| Save just Alpha and add Beta back | Returns just Alpha | Same. The client scans for additions. |
| Deny Movies after a save, then read and replace the order | Returns the order and accepts a new one | Both 404. Restoring access reveals the previous order. |

The [browser check](../tools/jellyfin/moonbase_ratings_order_web.py) uses
the release archive below. It blocks settings uploads and selects Modern in
local preferences because the default desktop style lacks the Playlist tab.
On the plugin it uses real discovery. On Bosh **Controlled Bosh Web** answers
only authenticated Ping in the browser. Pairing, ratings, library queries,
the drag and the reads after reopening go to the real server in both cases.

Two users on Jellyfin and two profiles on one Bosh account each like,
dislike and clear Alpha. They leave opposite ratings, open Audit, choose
Custom on Playlist and drag Alpha below Beta. The check requires the actual
POST of both IDs and a 204. A new browser context pairs again, rates Beta,
checks the saved order response and both numbered rows, sorts by My Rating
and filters to Like. The second profile starts with the shared order.
A separate device reads and clears the first profile's order. The ordinary
collection listing stays Alpha then Beta. These are browser sessions on
one computer. Native players remain part of [CLI-31](../specs/hand-checks.md#clients).

## Reproduce it

Use macOS with `sandbox-exec`, the [comparison tools](jellyfin-comparison.md),
Chrome, uv and curl. The recorded environment was macOS 27.2.1 on Apple silicon,
Chrome 159.0.8154.113 and Playwright 1.66.1. Run from the repository root.
The build can download dependencies. The comparison runs separately, with
outbound IP connections limited to loopback for the process and its children.
The browser allows only the test origin for HTTP and WebSocket traffic, disables
service workers and uses the [same web configuration](jellyfin-clients.md#repeat-the-run)
with network scanning off. No existing credentials, media or server address are inputs.

```sh
(
  set -eu
  scratch=$(mktemp -d)
  trap 'rm -rf "$scratch"' EXIT
  curl -fsSL https://github.com/Moonfin-Client/Plugin/releases/download/3.2.0/Moonfin.Server-3.2.0.0.zip -o "$scratch/plugin.zip"
  curl -fsSL https://github.com/Moonfin-Client/Moonfin-Core/releases/download/3.2.0/moonfin-web-v3.2.0.tar.gz -o "$scratch/web.tar.gz"
  curl -fsSL https://github.com/caddyserver/caddy/releases/download/v2.11.9/caddy_2.11.9_mac_arm64.tar.gz -o "$scratch/caddy.tar.gz"
  (cd "$scratch" && echo 'd075afc620376679a77b453399bf7ada264cab3280b2833e4ed1372abc0c1c13  caddy.tar.gz' | shasum -a 256 -c - && tar -xzf caddy.tar.gz caddy)
  uv venv --python 3.14.7 "$scratch/env"
  py="$scratch/env/bin/python"
  uv pip install --python "$py" playwright==1.66.1
  PYTHONPATH=tools/jellyfin "$py" -c 'from servers import build; build()'
  for run in 1 2; do
    PATH="$scratch:$PATH" "$py" tools/jellyfin/moonbase.py "$scratch/plugin.zip" "$scratch/web.tar.gz"
  done
)
```

- [Jellyfin v12.4](https://github.com/jellyfin/jellyfin/tree/83d0d0e7f76e23e2e085c8ff67d28b772d35967d)
  is built from the clean commit checked by [servers.py](../tools/jellyfin/servers.py).
  Its Git tree is `acc50a92bd468522d55754d0c27a91b7c237394e`.
  SHA-256 of `git archive HEAD` in that checkout is
  `f3e7fd4066fca2083a0408dde9303a0cc5a8f0b61a26965ec9ccf23f37f4a8be`.
- [Moonbase 3.2.0.0 for Jellyfin](https://github.com/Moonfin-Client/Plugin/releases/tag/3.2.0)
  has ZIP SHA-256 `1483801e320b1bcbe91420e92cb2e903591856329a1c3df8a5f169c554fc712d`.
  The [release manifest](https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/manifest.json)
  targets 10.10.0.0. The actual DLL loaded and returned version 3.2.0.0 on 12.4.
- [Moonfin Web 3.2.0](https://github.com/Moonfin-Client/Moonfin-Core/releases/tag/3.2.0),
  build 30000170, has tarball SHA-256
  `f652b9040986968b5180289c60165c26fe5e4fb8883ce228e428236046b65261`.
  The harness checks both release downloads before extracting each.
  Caddy serves this same archive at `/Moonfin/Web/` on all servers, including the
  plugin runs. The plugin serves the API. Its bundled web assets aren't tested.

The [direct probes](../tools/jellyfin/moonbase.py) start five disposable servers
in turn. Each scans two generated films, makes a collection, signs the owner in
on two devices and denies a separate account access to Movies. The
[browser check](../tools/jellyfin/moonbase_web.py) pairs with Quick Connect,
opens Alpha and signs out. On Bosh it uses Viewer, a second profile on the
owner's account. Each sign-out removes the player's session. The three plugin
runs install into a new data directory before startup. Only the defaults and
disabled runs set plugin configuration.

Expect five PASS lines and COMPLETE per run. Each Web tuple gives a fixed route
label, method, status and whether the request carried a MediaBrowser token.
Repeated calls collapse into one tuple. Background calls can vary. On failure
use the last step and source line. Never publish raw traffic, traces, logs,
screenshots, database contents or local paths.

## What the released browser did

The tables use paths under `/Moonfin/` unless a leading slash says otherwise.
Every selected API call carried `Authorization: MediaBrowser …` with a token
except the pack images. Ping was a GET without a profile query. The client
read the desktop profile separately. There was no GET Defaults, HEAD Settings
or full-envelope save in this flow.

| Server or control | Ping and startup | Observed result |
|---|---|---|
| Bosh at `71f88d9fd` and unmodified Jellyfin | 404 | Skip setup led to Home and Alpha. No settings pull, push, stream or Messages. |
| Jellyfin with Moonbase, sync disabled in configuration | 200 with `settingsSyncEnabled: false` | Same fallback even with the plugin's individual feature flags. |
| Moonbase without defaults or saved settings | 200, GET Settings/Resolved/desktop 404 | GET Messages, Themes and similar items succeeded. No settings POST or stream before sign-out. |
| Moonbase with global 24-hour clock on and desktop autoplay off | 200, resolved GET 200 | GET Settings/Stream and POST Settings/Profile/desktop both succeeded. No manual sync was needed. My Rating requested UserRatings/Mine. Opening the collection requested its Order. The picture picker loaded Avatars and anonymous thumbnails. |
| Browser control on that plugin, in a new context after deleting the settings | Substitute only `{"pushSupported":false}` for Ping and `{}` for the desktop read, both 200 | Sync starts. The harness now blocks the attempted upload. My Rating and collection order still invoke the plugin. No Messages or Moonbase similar request. This tests the released client's gates, not a Bosh implementation. |

The active plugin also got GET Seerr/Config despite Seerr being off, GET
Seerr/Status, GET Themes with `schemaVersion`, and notification preference
requests. The full response enabled GET Notifications/History, GET
LiveTv/Recordings/Incomplete and POST LiveTv/Owners/Lookup. Independent GET
probes included Pin, WatchParty/Config, Games/Libraries, AnimeMarkers/Items and
PosterBadges/Items even on servers without the plugin. Requests to an absent
plugin can be normal. No external account was connected.

## What a successful Ping means

The [API reference](https://github.com/Moonfin-Client/Plugin/wiki/API-Reference)
and [sync guide](https://github.com/Moonfin-Client/Plugin/wiki/Settings-Sync)
were checked against wiki revision `9a2278ba76ebc64d04a255cac3f3dd856d405f90`,
the [Jellyfin controller][controller] and the pinned [client][sync].
The following conditions come from source unless observed above.

- The [reader][sync] accepts camelCase or PascalCase. Only a Boolean false for
  `installed` or `settingsSyncEnabled` vetoes an otherwise valid object.
  Missing, null and mistyped values do not. A 404 records a missing plugin.
  A failed read can retry three times at five-second intervals. Neither is a
  positive discovery. Use the existing 404 fallback.
- Missing `pushSupported` means **true**, as on a fresh plugin. Set it explicitly
  false. Also send false for unsupported `notificationCenter`, `avatarsSupported`,
  `messagesSupported`, `recommendationsSupported`, `seerrEnabled`, `mdblistAvailable`,
  `tmdbAvailable`, `tmdbThumbsSupported`, `tmdbPersonLinksSupported`,
  `tmdbReviewsSupported`, `tmdbDetailsSupported`, `discoverChartsSupported`,
  `smartSearchEnabled`, `calendarAvailable`, `calendarReminders`, `arrQueueAvailable`,
  `clientLogSupported`, `incompleteRecordingsSupported`, `extendedCompleteShowingsSupported`
  and `recordingOwnersSupported`. Those default off in this reader. Omit service
  URLs. Keep `pinSupported` and `socketRelay` false too. The Sync reader doesn't
  use them to suppress other services' probes.
- Availability alone enables settings, [My Rating for one library][rating],
  [personal collection order][order], [IMDb Lists and Seasonal][rows], and
  [legacy notification choices][notifications] on Jellyfin. A false
  `notificationCenter` removes the newer center, not all notification settings.
  Local keys can qualify additional external rows. Themes and Seerr configuration
  are probed regardless of their usefulness. A silent failed save is especially
  misleading because [reorder updates the local list first][drag].
- [First login][login] selects the saved sync target or device form factor.
  A resolved object, even empty, enables local sync, applies settings, marks
  initialization and opens the stream. A missing object returns before those
  steps. Initialization is per server, while the sign-in read tracks the user
  too. A later login with local sync off can still load themes and open the
  stream for other events. Server-disabled sync takes the earlier veto.
  See [the running app checks](moonbase-compatibility.md#what-the-release-did).

**Minimum before discovery.** Require authentication, real enabled sync, working
profile reads and writes, resets, defaults and bounded events. Support ratings
and order first or alongside discovery. Check the unflagged controls above on
the target release. If any still advertise broken actions, keep Ping unavailable
until the client gates them or the owner approves another solution. Do not
enable outside services to fill the gap. A future positive answer should carry
truthful version information, `installed: true`, `settingsSyncEnabled: true`,
only safe device defaults and the explicit negatives above. Never use a dummy
successful Ping or an empty resolved profile to signal absence.

## Settings and events for JF19

The direct requests use the same MediaBrowser authentication as the browser.
Without it the plugin returned 401 for Ping, settings, the stream and the
feature reads below. Before JF19, Bosh and plain Jellyfin returned 404 for the selected
GETs and HEAD. For the tested unmounted POSTs and DELETEs Bosh returned 405
and plain Jellyfin returned 404. With sync disabled the plugin returned 503
for all tested settings methods, the stream and Messages, but Defaults still
returned 200 with `{}`.

| Request to the enabled plugin | Direct result |
|---|---|
| GET Ping?profile=desktop | 200 with `installed`, `version`, `settingsSyncEnabled` and capability flags. With defaults, `defaultSettings` contains global and desktop values. No defaults on a fresh install. |
| GET Defaults | 200 with an empty object on a fresh install. The controller reads global defaults. |
| GET and HEAD Settings | 404 initially and after reset, 200 after save. GET returns a version 2 envelope with `schemaVersion`, `lastUpdated`, `lastUpdatedBy`, `syncEnabled`, `global` and any device objects. HEAD has no body. |
| POST Settings | `{"settings":{"global":{"use24HourClock":true}},"mergeMode":"merge"}` creates a record. Merging `autoplayNextEpisode: false` keeps the clock. `replace` with the clock alone removes autoplay. 200 with `Success`, `Created`, `UserId`. Missing settings gives 400. |
| GET Settings/Resolved/{profile} | 200 flat object, 404 with neither settings nor defaults, 400 for unknown profile. Resolution uses device override, global, device default, global default, then the client's local fallback. |
| POST Settings/Profile/{profile} | `{"profile":{"use24HourClock":false},"clientId":"moonfin-flutter"}` on desktop overrides true. The other device sees false for desktop and true for global, mobile and TV. Same save response. |
| DELETE Settings/Profile/{profile} and DELETE Settings | 200 with `Success` and `Message`. Removing desktop restores inheritance. Removing global alone returns 400. The [client reset][reset] deletes the entire envelope for global, cancels the pending push, restores local defaults and pulls again. |
| GET Settings/Stream | 200 `text/event-stream`. After `:connected` and a blank line, a save from another device emits `data: {"type":"settingsUpdated"}` and a blank line. |

The [controller][controller] sends `:heartbeat` after 30 idle seconds. The
[client][events] reads lines, pulls settings on `settingsUpdated`, refreshes
messages on `messagesChanged` or `adminMessage` and reconnects with delays
from one to 30 seconds and a 75-second idle timeout. The [store][store]
suppresses unchanged merge echoes. Don't rely on a reset sending an event.

A restricted account had no copy of the owner's settings, ratings or order.
Its open stream received no event during the half second after the second
device saw the owner's update.
Logout and a password change invalidated different tokens. New authenticated
reads and stream opens with those tokens returned 401 on Moonbase. **An open
stream still received a settings event after logout.** It contained only
the event type. Bosh binds each subscription to a live session and
profile, stops delivery on logout or revocation and bounds subscriber
counts and queues. It rechecks access on every read. A device class is never
an account or Bosh profile selector. Keep Jellyfin display preferences separate.

### What crosses the wire

The browser sent a whole profile with `clientId: "moonfin-flutter"`, including
`use24HourClock`, `autoplayNextEpisode`, `homeSections` and `seerrRows`.
An exploratory capture counted 411 fields on one push and 413 on another.
The [field table][fields] covers appearance, controls, playback, language,
downloads, libraries, parental settings and third-party choices. The
[serializer][serializer] adds row layouts, hidden content preferences, rating
sources, media bar choices and Seerr filters. Counts vary with local state.

The clean browser had no keys. Despite the table's receive-only markers, the
serializer explicitly adds nonempty `mdblistApiKey` and `tmdbApiKey` unless
the string is `null`. [Applying settings][keys] preserves a local key when
the remote value is missing, empty or the string `null`. A direct POST with
synthetic markers returned both and `seerrApiKey` in another device's resolved profile.
The plugin can also fill keys from server configuration. Never copy that
behavior. No real integration or key was used.

Start with **only** Boolean `use24HourClock` and `autoplayNextEpisode` in each
of the four profiles. Bound the whole body before parsing, accept only these
typed values and project them into a new record. Drop all other fields before
storage, logging, events or replies, including nested objects, unknown fields,
`seerrApiKey`, service addresses, provider settings, user and library IDs,
PINs, credentials, tokens and client-supplied identifiers. Don't forward
anything. Verify that partial replies preserve local choices. Server filtering
cannot prevent the initial transmission of personal keys. If the client
must keep them exclusively on the device, require a client fix before discovery.

## Similar titles and download progress on Bosh

[JF21](https://github.com/sibartlett/bosh/issues/1131) adds two authenticated
[reads](../specs/jellyfin.md#moonbase-similar-titles-and-download-progress).
Run the [same commands](#reproduce-it) above. Count these two operations
with the other Moonbase registrations, outside the standard inventory.

- **Released Web 3.2.0** gets 404 for Ping on Bosh and plain Jellyfin.
  Opening Alpha sends neither extension request. On the enabled plugin
  it requests similar titles. Web hands downloads to the browser.
- **Controlled Bosh Web** also sets `recommendationsSupported` in the
  browser's replacement Ping. With settings uploads blocked, opening Alpha
  requests 20 similar items as Viewer. Bosh returns Beta and Web shows
  it under More Like This. On an empty list or a failed request the
  [client][similar] scores titles locally. The server preference can
  use ordinary Jellyfin Similar.
- **Direct requests** check limits, exclusions, missing items and current
  access. Bosh gives the same 404 for a hidden and a missing source.
  The plugin returns an empty list for the hidden one. Both treat zero
  and negative limits as the default. Bosh uses its existing 60-title
  ranking. The plugin caps the limit at 200.

The JF18 probes below checked idle sessions. The new
[progress probe](../tools/jellyfin/moonbase_similar_progress.py) gives
Alpha enough frames to poll during a real encode. It sends the
[native request shape][stream-request] with a fresh `PlaySessionId` and
`Static=false` to both servers. With the plugin, `Transcodes/Mine`
returns the same ID, a percentage, the current position and duration
in ticks and a start time. A second device on the same profile gets
nothing. The job disappears after completion.

Bosh returns the original bytes. A separate real conversion for a Bosh
browser under the same profile stays out of both app sessions' responses,
even when the request supplies its device and job IDs. The app cannot
start a progressive conversion under [current delivery rules](../specs/jellyfin.md#downloads).
There is no Bosh job to associate with that play session. The [native
poller][download] waits on an empty list and stops on an error, leaving
progress indeterminate. This is a protocol replay and a source reading.
No native app, displayed estimate or physical device was verified.
Keep discovery and the recommendations flag off.

[stream-request]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/download_service.dart#L2263-L2314

## Feature probes and follow-up

**JF20 — ratings and order.** Web requested GET UserRatings/Mine when sorting
by My Rating. Direct Jellyfin POSTs to `/UserItems/{id}/Rating?likes=true`
and `likes=false` yielded `Items` entries with `ItemId`, numeric `Rating`
(10 or 1) and `Likes` (true or false). DELETE removed the rating. The
[client][rating] sorts the returned IDs locally, then loads items. Empty
ratings give an empty page. Failure returns no rating map. Reuse Bosh ratings
and filter every ID by current visibility.

Opening Audit from Alpha's Collections tab fetched GET Collections/{id}/Order.
A direct POST of a JSON array of ID strings returned 204. GET on the second
device returned the same order, the other account got `[]`, and posting `[]`
cleared it. A missing collection read as `[]`. Blank and duplicate IDs
disappeared, but a nonexistent member survived. The [plugin][collection]
caps the list at 5,000. Validate visible membership and bound writes in Bosh.
Keep personal order separate from shared edits. The client accepts 200 or
204 and can attempt early reads before Ping. See the [JF20 checks](#personal-ratings-and-collection-order) for the drag and reopen.

**JF21 — similar items and downloads.** With `recommendationsSupported`,
Alpha requested GET Items/{id}/Similar with `limit` and `userId`.
The [details client][similar] asks for 20 and falls back to local scoring
on an empty or failed Moonbase result. Its separate server mode can use
`/Items/{id}/Similar?bypass=moonfin`. Direct limit 1 returned Beta in
`Items` with `TotalRecordCount: 1`. The restricted caller got 200 with
zero items for the hidden source. A missing source gave 404. Check the
source and every result in Bosh. Never let a query select someone else's
visibility.

GET Transcodes/Mine returned `[]` for three idle sessions. No running job
was observed. [Web hands downloads to the browser][web-download] before
the native polling branch. For a converted download without a server ticket,
[native code][download] polls every four seconds without a Ping gate. It
matches `PlaySessionId`, uses `CompletionPercentage`, and estimates time
from `PositionTicks`, `RuntimeTicks` and `StartTime` or elapsed time and
percentage. A missing match waits, a failed request stops polling with
indeterminate progress. The [plugin][jobs] filters active progressive jobs
by device ID. Require a real match to the caller, session, device and allowed
job in Bosh. Omit unknown metrics, paths and other jobs. Keep existing download
permissions and delivery. Check active, canceled, failed and completed jobs
on native clients before claiming support.

**JF22 — messages and avatars.** GET Messages with `messagesSupported`
returned `{"items":[]}` on a fresh plugin. With seeded inbox messages
the owner got the notice then the staff message, the restricted user only
the notice, and neither got the expired one. The [controller][messages]
filters by audience, inclusive start and exclusive end in UTC. Entries
include `Id`, `Title`, `Body`, `Color`, `Delivery` and `CreatedUtc`.
Don't relay audience lists, author IDs, private activity or arbitrary links.
Use only existing announcements intended for that audience. Keep the flag
off without a suitable source. Verify live invalidation, expiry and switches.

The picture picker needs `avatarsSupported` and permission to change the
picture. GET Avatars returned `version` and 185 `avatars` with `id`, `group`
and `label`. Web loaded anonymous GET Avatars/{id}/Thumb. Using the first picture fetched
the full WebP without a token, then authenticated POST
`/Users/{id}/Images/Primary` returned 204. Direct checks
verified PNG thumbnails, WebP at Avatars/{id} and identical bytes encoded
as text at Avatars/{id}/Base64. Each allowed anonymous reads, cached for
one year as public and immutable, and returned 404 for a missing ID.
The [client][avatars] versions image URLs with `v`. No Base64 request was seen from Web.
Keep the flag off until distributable pack art and a permitted upload path
are verified. Never put private profile pictures in this public pack.

**JF23 — [combined verification](moonbase-compatibility.md).** The released
browser and the protocol probes ran on the combined server. Native players
still need [CLI-34 and CLI-35](../specs/hand-checks.md#clients). Keep proxies,
external services, games, watch parties, PIN sign-in, administrator routes,
log uploads and push delivery outside Bosh's proposed subset.

[controller]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Api/MoonfinController.cs
[store]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Services/MoonfinSettingsService.cs
[collection]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Services/CollectionOrderService.cs
[messages]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Api/MoonfinMessagesController.cs
[jobs]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Api/MoonfinTranscodesController.cs#L134-L177
[sync]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L320-L548
[order]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L1364-L1462
[login]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L667-L750
[events]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L766-L970
[reset]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L1515-L1587
[notifications]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L216-L237
[keys]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L2009-L2084
[serializer]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L3016-L3079
[fields]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/synced_fields.dart
[rows]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/ui/screens/settings/panel/home_screen_category_screen.dart#L419-L455
[rating]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/viewmodels/library_browse_view_model.dart
[drag]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/viewmodels/item_detail_view_model.dart#L2089-L2121
[similar]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/viewmodels/item_detail_view_model.dart#L3199-L3235
[web-download]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/download_service.dart#L2438-L2478
[download]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/download_service.dart#L1791-L1855
[avatars]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/avatar_pack_service.dart

## Messages and avatars on Bosh

[JF22](https://github.com/sibartlett/bosh/issues/1132) keeps
[both features unavailable](../specs/jellyfin.md#moonbase-messages-and-avatars).
The [policy](../crates/jellyfin/src/moonbase.rs) sets both flags false.
The real Ping still returns 404. No routes or permissions change.

**Messages.** The [inbox](../crates/notifications/src/inbox.rs) holds
follows, list changes, requests and downloads for a profile. Security
notices go to the main profile. Even a notice about a server update is
[for administrators](../specs/notifications.md#for-administrators).
A [remote message](../specs/jellyfin.md#sessions-and-remote-control) is
for a particular player. None supplies an announcement intended for reuse
with a defined audience, order and lifetime. Keep the feed off unless
there is an approved source with those rules. A client should only get
the entries it may read, without audience lists or author IDs.

**Avatars.** The [demo portraits](../demo/household.ts) stand for sample
profiles. Bosh has no approved pack for anonymous distribution. Even with
artwork, [Jellyfin picture routes](../crates/jellyfin/src/users.rs) only
read pictures. The [Bosh upload](../crates/api/src/household.rs) requires
a browser session. [Only the profile itself or its account's main profile](../crates/accounts/src/household.rs)
can set the picture. A Jellyfin token gives no such write access. Keep the picker off
until both a pack and an app upload policy are approved separately.

Run the [commands above](#reproduce-it) and `cargo test -p jellyfin moonbase`
from the repository root. The [router tests](../crates/jellyfin/tests/it/apps/moonbase/messages_avatars.rs)
use two profiles of one account. Neither gets messages, even when naming
the other. A settings save containing a message still gives only
`settingsUpdated` to the writer and nothing to the other profile.
Reopening the stream doesn't replay it. After a browser
upload, an anonymous loader with a valid tag gets a privately cached PNG.
Neither the tag nor the profile ID opens any avatar variant. An anonymous
caller, the owner and the second profile all get 405 on Moonfin's upload
path. The original bytes survive.

The [direct plugin checks](../tools/jellyfin/moonbase_messages_avatars.py)
use the seeded inbox on the defaults server. A future start and a past
end each hide an entry. Reordering the two active entries through the
plugin's existing editor sends both accounts only
`{"type":"messagesChanged"}`. The next GET gives the owner the new order
and the restricted account just the notice. Reordering while disconnected
and reading after reconnect restores the original order. Signing in to the
restricted account with the second device's name still returns only the
notice, even with the owner's ID in the query. These direct checks use fixed
dates. The [running Web check](moonbase-compatibility.md#what-the-release-did)
also measures expiry in an open inbox.

In **Controlled plugin Web**, two new browser contexts substitute Ping
on the defaults server, with push off and all browser settings writes
blocked. With only messages enabled, the picture menu has no avatar
choice. Turning local sync off after initialization and reloading opens
the stream again without a desktop settings pull. A reorder triggers a
fresh GET with the new order. With only avatars enabled, the picker loads
the manifest without a Messages request. Disabling sync on the server
instead gives 503 for a direct Messages read and stops Web from asking
for either feature.

The [unmodified Web run](#what-the-released-browser-did) on that plugin
exercises selection and upload. The [direct checks](../tools/jellyfin/moonbase.py)
cover missing IDs, content types, anonymous caching and Base64. On Bosh
and plain Jellyfin the release pairs and browses with neither feature.
The [account switch](../tools/jellyfin/moonbase_switch.py) also exercises
the running release. Native caches still need device checks.
