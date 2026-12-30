# Compare Bosh with Jellyfin 12.4

From the repository root on macOS or Linux, with [Bosh’s build tools](../README.md#run-from-source),
Git, Bun, Python 3.11 or later, the .NET 10 SDK, `ps`, FFmpeg (including libx264 and AAC) and ffprobe on PATH, run

```sh
python3 tools/jellyfin/compare.py
```

The first build needs network access. The command builds this checkout’s Bosh and transcoder and a clean
[Jellyfin v12.4](https://github.com/jellyfin/jellyfin/tree/83d0d0e7f76e23e2e085c8ff67d28b772d35967d)
checkout in `~/.cache/bosh-comparison/upstream`. It checks the commit and working tree before building.
If the checkout has changed, move it aside and rerun. Parallel worktrees share that build.

Each run starts fresh servers on separate loopback ports, with disposable accounts, a browser session for
Bosh administration and a Movies library. Both scan the same two generated MP4s. The program verifies the
advertised version, the scanned movies and each PlaybackInfo duration (600 and 610 seconds) and tracks
(H.264 and AAC) before testing playback. It exercises destructive operations, including deleting Beta at
the end of the access checks. It accepts no server address, media directory or credentials. The temporary
directory holds both databases, media and logs, and goes away when the servers stop.

## Reading the report

A successful run ends with `PASS both clean runs matched every expectation`. Each run compares both servers
with the same [checked-in expectations](../tools/jellyfin/expected/). The [follow-up audit](jellyfin-audit.md#coverage)
separates the original 310 cases from the added controls on the same 132 paths.
On December 30, both clean runs matched the updated expectations for all 1,575 cases.
With the [SyncPlay routes](jellyfin-endpoints.md#joining-playback) included, each run had
183 primary requests (34 status and 33 field differences), 141 variants (15 and 41)
and 1,251 other checks (82 and 494). The separate [Jellyfin Web run](../bench-results/2026-12-30-mac.md)
used the actual menu and players against Bosh.

The table records [the audit in #1118](https://github.com/sibartlett/bosh/pull/1118).
See the [NFO](#populated-items-and-pictures), [picture](#picture-bounds-and-caching),
[paging and audio](#movie-pages-and-audio-languages) and [playback profile](#playback-profiles) follow-ups for later counts.

| Paired cases per run | Count | Different HTTP statuses | Same status, different fields |
| --- | ---: | ---: | ---: |
| [Explicit operations](jellyfin-endpoints.md), including aliases, nine HEADs and the socket upgrade | 169 | 20 | 33 |
| [Additional audit inputs](jellyfin-audit.md#the-141-additional-requests-counted-above) | 141 | 15 | 43 |
| Additional controls, writes and reads | 1,082 | 75 | 478 |
| Total | 1,392 | 110 | 554 |

Setup and readiness checks are separate. A pass means both sides match the recorded behavior.
For example, both save the sort, but the next GET differs in preference ID and built-in settings.
The field count includes differences in types, selected headers, bytes, later reads and socket delivery.
Each case counts at most once, with status taking precedence.

- `MISMATCH` gives a case, server and changed fields. A missing case, a new case without expectations or
  a newly mounted method also fails the command. Use `python3 tools/jellyfin/compare.py --routes` to check
  registrations alone. The [reader](../tools/jellyfin/inventory.py) follows the router’s merge calls and
  explicit method chains. It checks the [Moonbase extension](moonbase.md#direct-settings-on-bosh)
  against a separate list. Those methods and their cases stay outside the standard totals.
  Update the reader if the registration style changes. Automatic HEAD, OPTIONS, UDP discovery
  and alternate mount points are outside the inventory.
- `FIXTURE` or `INCOMPLETE` means the run could not finish. It exits unsuccessfully. Check prerequisites,
  the pinned checkout and the last case shown. Build output, server logs, request URLs, passwords, pairing
  codes, tokens and file paths stay out of the report.
- The report lists missing fixtures separately. The [open checks](jellyfin-audit.md#u1-what-still-needs-verification)
  include person photos, marker providers, hardware tuners, recording in real apps and remote
  browsing on real devices. Empty responses and invalid requests cover only those inputs.
  See the separate checks for [event recovery](#event-recovery) and
  [released clients](jellyfin-clients.md). Broad SDK and emulator checks belong to
  [#484](https://github.com/sibartlett/bosh/issues/484).

## Running in CI

The [Jellyfin comparison workflow](../.github/workflows/jellyfin-comparison.yml) runs on the
public repository’s default branch on Wednesdays at 05:37 UTC. To start it by hand, choose
**Actions → Jellyfin comparison → Run workflow** on `main`, or run
`gh workflow run jellyfin-comparison.yml --ref main` from the repository root with write access.
GitHub [requires the workflow on the default branch](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#workflow_dispatch)
before the first dispatch. Other branches and tags can’t start the comparison. It runs one at a time
and lets the current run finish. Pull requests, pushes and releases don’t start it.

The job uses a fresh [standard Ubuntu 24.04 ARM64 runner](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#standard-github-hosted-runners-for-public-repositories).
These [runner minutes are free for public repositories](https://docs.github.com/en/billing/concepts/product-billing/github-actions).
It needs read access to the source, no project secrets, cache, uploaded artifacts or settings changes.
Ask the owner before adding costs or changing settings.

1. To reproduce the job on a clean Ubuntu 24.04 checkout, install the tools above and the
   `procps`, `time` and `coreutils` packages. From the root run
   `/usr/bin/time -f 'elapsed %es, peak RSS %M KiB, user %Us system %Ss' bash scripts/jellyfin-comparison.sh`.
   The [script](../scripts/jellyfin-comparison.sh) runs the Python tests, route inventory and
   both comparisons. It gives the build and comparisons 90 minutes, then a minute for the
   servers to stop. The whole job has 110 minutes including installation. The job discards the
   machine after each run.
2. In **Test, check routes and compare twice**, check the versions, operation count, both sets
   of counts and final pass. Record the commit, job duration, elapsed and CPU seconds, largest
   individual process’s peak resident memory in KiB and change in free disk space in MiB.
   The disk readings bracket the script, so they miss temporary media removed along the way.
3. On failure, keep the failed run. Reproduce the failing stage at its commit with the local
   commands here. The [public report](../tools/jellyfin/ci_report.py) omits raw test output,
   exception details, response values and unknown names. For a mismatch, find the case in
   the expectations and follow [Changing a case](#changing-a-case). For setup or timeout
   failures, check the tools, pinned checkout and resources first. Record intermittent failures
   even if a second run passes. Never attach raw logs, databases, media, credentials or request URLs.

To move to another Jellyfin release, review its source and confirm the release tag’s full
commit independently. Update the clone tag, `PIN` and advertised version checks in
[servers.py](../tools/jellyfin/servers.py) together with the prerequisites and references here.
Use a fresh checkout of the reference server. Review every changed case on both sides against
the [intentional differences](#differences-to-preserve-or-revisit) and the [spec](../specs/jellyfin.md).
Keep the old and new measurements with the review. Never accept a new baseline just to clear a failure.

## Changing a case

1. Find its method and path in the [inventory](jellyfin-endpoints.md). The Markdown reference `b26`, for
   example, means `GET /items`. A bare number in [cases.py](../tools/jellyfin/cases.py) selects that
   operation. Its default user is the owner and its default item is Alpha. The [probe](../tools/jellyfin/probe.py)
   fills the template. `v-` marks one of the 141 variants, `x-` an additional check. For a new operation,
   append an inventory row with a fresh number and add its primary probe.
2. Add a request to the relevant function, for example
   `p(26, "B2", "x-width", MOVIES + "&MinWidth=9999")` with a unique label. Include a read after a write.
   Each function has its own expectation file. A new area needs a function in `AREAS` and its own file.
   Check the bare movies before edits. Permission checks need the lists and logout ends the
   shared fixture. The populated catalog uses fresh servers.
3. Run `python3 tools/jellyfin/compare.py --show browse` (replace `browse` with the function name). It
   runs the same sequence and prints the selected area’s sanitized rows. Each JSON line gives case, method
   and template, [finding](jellyfin-audit.md), Bosh result and Jellyfin result. Inspect the changed fields
   against the spec and fix. Update only the reviewed lines, keeping the input, finding and regression
   check together. The command never rewrites expectations. Add the corresponding product regression test
   in the affected crate when changing behavior.
4. Run `python3 -m unittest discover -s tools/jellyfin` for the fast checks. The control compares unchanged
   rows, then changes just Bosh’s saved sort and checks for `b156.v-saved Bosh.body.SortBy`. Run the full
   command again to verify both clean runs.

The probe selects fields by operation. It keeps list order, totals, start indexes, missing fields, nulls,
play counts, ticks and explicit dates. It maps users, movies, views, sources, collections, playlists and
entries across calls. A recent server-generated playback date becomes `now`. Playlist duration can change
during a rename while Jellyfin refreshes it, so the rename check uses the name and the subsequent entry
reads. Media checks include MIME type, byte count, range headers and the MP4 signature. Check the exact
field selection before relying on a result. Add new fields explicitly and keep unknown strings out of reports.

### Populated items and pictures

The [catalog fixture](../tools/jellyfin/catalog.py) runs on separate servers so Alpha's new
poster and sidecar metadata don't turn the original missing-image requests into successes.
Run `python3 tools/jellyfin/item_queries.py` for just the [NFO controls](../tools/jellyfin/item_queries.py).
Both servers must print `PASS`. Those setup assertions also run with the full suite. Only the
[paired projections](../tools/jellyfin/expected/catalog.jsonl) enter the counts.

**JF12 (#1119).** The two new tag queries bring each run to 1,394 paired cases, including
1,084 additional controls. The totals stay at 110 different statuses and 554 same-status
differences. Both filter lists with a library ID now agree. The new tag queries each differ
on the same permission fields as the two actor queries.

- In #1118 the movie parser skipped actors and tags. The scanner discarded the episode rating
  after parsing it. Bosh stored Drama but no cast or tag for Alpha, and the episode title First
  without PG. The [scanner tests](../crates/scan/tests/it/nfo.rs) and
  [episode tests](../crates/scan/tests/it/shows.rs) check the stored values across scans.
- Both servers now return Sample Actor and the tag Sample on Alpha's detail and on both movie
  lists with `Fields=Tags,People`. The plot, Drama, PG, two provider IDs and lock still pass
  their controls. Both routes find only Alpha for `Person=Sample Actor` and `Tags=Sample`
  (`b26` and `b27`, `x-actor` and `x-tag`). Lowercase matches the tag only. Partial names
  match neither. Bosh also sends `CanDelete=false` and `CanDownload=true` on these lists.
  Movie details still differ on delete rights and paths.
- Both servers return PG on First. With `HasOfficialRating=true` both find the episode,
  season and series. With false both find only the second episode. The
  [list tests](../crates/jellyfin/tests/it/list_queries.rs) check that a hidden episode
  can't supply its parents' match and that a public tag doesn't reveal private labels.
- With just the library ID, neither server lists an audio language. Adding
  `IncludeItemTypes=Movie` now lists the same undetermined audio on both servers,
  with and without the NFO (`b1.x-nfo-movies`, `b1.x-movies`).

### Movie pages and audio languages

**JF17 (#1124).** The 27 new controls bring the total to 1,424 paired cases.
Of these, 112 differ on status and 565 on other fields at the same status.
The other 747 match on the fields measured. The two new status differences
are the restricted selections below.

For [both movie routes](../tools/jellyfin/expected/browse.jsonl), ask for
`Recursive=true&IncludeItemTypes=Movie&Limit=1`. For −1 the IDs and totals already
matched before the fix. The reported index now matches too. The original requests
without a limit still return Alpha then Beta. The permission fields still differ.

| StartIndex sent | IDs in order | TotalRecordCount | StartIndex returned by both |
| ---: | --- | ---: | ---: |
| −1 | Alpha | 2 | −1 |
| 0 | Alpha | 2 | 0 |
| 1 | Beta | 2 | 1 |
| 9 | None | 2 | 9 |

The [empty artist pages](../tools/jellyfin/expected/query_variants.jsonl) both return
`Items=[]`, total zero and start 1 for `limit=1&startIndex=1`. Both servers reject
2147483648 with 400 on all four routes. The [released client](jellyfin-clients.md#movie-pages-and-the-audio-filter)
used positive offsets for movies. We saw no request for either artist list.

For `/Items/Filters2` with `IncludeItemTypes=Movie` and the Movies `ParentId`, the
[second catalog fixture](../tools/jellyfin/catalog.py) remuxes Alpha's AAC as `eng`
and leaves Beta's as `und`. Bosh used to drop the second choice and find nothing
for `AudioLanguages=und`. Both servers now find Beta. Both find Alpha for `eng`.
Bosh keeps its existing English label where Jellyfin says “English (eng)”.
With both tracks tagged English, only `eng` appears and `und` finds neither movie.
With neither tagged, `und` finds both. Sending the word `Undetermined` finds nothing.

- In a separate six-film scan, we added an English MP4, a Matroska file with
  no audio language tag, an MP4 with both English and `und` tracks and one
  with no audio to the two original movies. Both servers returned four movies
  for `und`, two for `eng` and five distinct movies for `und,eng`. The silent
  movie never matched.
- With Movies hidden, [the member](../tools/jellyfin/expected/catalog.jsonl)
  gets no choices or matches on either server without a parent. Given the hidden
  library ID, Jellyfin lists both languages and returns 401 on selection.
  Bosh returns 200 with empty choices and pages, keeping hidden tracks private.

### Picture bounds and caching

**JF15 (#1122).** The [paired catalog](../tools/jellyfin/expected/catalog.jsonl)
replays both Moonfin requests and Home Assistant's request from
[the released clients](jellyfin-clients.md#inputs-for-jf15-and-jf17). The three
new cases bring each run to 1,397 cases, including 1,087 additional controls.
There are 110 different statuses, 557 other differences at equal status and
730 matching projections. The three new cases differ on caching.

Run `python3 tools/jellyfin/pictures.py` from the root with the same prerequisites.
Expect `PASS Bosh pictures` and `PASS Jellyfin pictures`. This separate check
uses fresh servers and direct HTTP requests. It tests ten sizes and formats
on each of three generated JPEGs at all four addresses, 120 decodes per server,
outside the paired totals. FFprobe must read one frame. The fixture replaces
Alpha's poster and the main profile's picture twice. It checks both
`/Items/{id}/Images/Primary` and `/Items/{id}/Images/Primary/0`, and both
`/UserImage?userId={id}` and `/Users/{id}/Images/Primary`.

| Request | Portrait 640×960 | Landscape 960×640 | Square 640×640 |
| --- | --- | --- | --- |
| No size | 640×960 | 960×640 | 640×640 |
| `width=200` | 200×300 | 200×133 | 200×200 |
| `height=280` or either Moonfin limit | 187×280 | 420×280 | 280×280 |
| `width=240&height=240` | 160×240 | 240×160 | 240×240 |
| `MaxWidth=500&format=jpg` | 500×750 | 500×333 | 500×500 |
| `maxWidth=239` | 239×359 | 239×159 | 239×239 |
| `maxWidth=240&format=png` | 240×360 | 240×160 | 240×240 |
| `maxWidth=241` | 241×362 | 241×161 | 241×241 |

- The table gives Bosh's decoded sizes. The paired catalog also checks that
  `maxWidth=200` gives a 200×300 poster on both servers. On both profile routes
  `maxWidth=160` gives 160×240 on Bosh and 640×960 on Jellyfin.
  Both servers send PNG for the PNG request
  and JPEG for the rest. Jellyfin returns the original dimensions on both profile
  routes. For items it stretches the two non-square sources to 240×240 and returns
  239×358 for the portrait at width 239. Bosh fits the full frame without stretching
  or cropping, bounds avatars to avoid sending the full picture, and rounds a
  half pixel up as it does for its own cards. A one-pixel tie doesn't establish a
  rendering fault. The [resize tests](../crates/metadata/src/resize/tests/sizes.rs)
  cover all card boundaries, orientation, distinct heights at the same width,
  cache reuse after restart and sizes left off disk.
- Untagged pictures are private with `no-cache` and an ETag on Bosh, public
  without an ETag on Jellyfin. With a current tag both use a year and
  `immutable`, private on Bosh and public on Jellyfin. HEAD has the same type,
  length, cache directive and ETag as GET with an empty body. Repeated GETs
  return the same bytes. Matching `If-None-Match` gives 304 for GET and HEAD.
  After replacement both change the tag, validator and bytes. With the old
  tag and validator Bosh returns 200 with new bytes and `private, no-cache`.
  Jellyfin returns 304 with the old validator.
- Missing pictures give 404. A second account with the tagged item validator
  gets 304 on both servers, then 404 on GET and HEAD after losing Movies.
  With the profile validator but no tag it gets 404 on Bosh and 200 on Jellyfin.
  A loader without a token revalidating a tagged profile picture gets 304 on
  both, then 404 only on Bosh after sign-out. Keep [the access rules](../specs/jellyfin.md#pictures).
  These are requests that reached the server. A device may keep a downloaded
  copy. [CLI-19 and CLI-31 through CLI-33](../specs/hand-checks.md#clients)
  cover real devices and app caches.

### Sign-in and library limits

[Viewer](../tools/jellyfin/expected/catalog.jsonl) is a second profile of the administrator's
account on Bosh and an independent user on Jellyfin, which has no equivalent account grouping.
Member is a different account on both. All three use separate devices.

1. The administrator and Member sign in by password. Viewer initiates Quick Connect on a new
   device. Both report a pending code. App approval gets 403 on Bosh and 200 on Jellyfin.
   The signed-in Bosh browser selects Viewer. Both polls now report approval with the original
   secret. `b101.x-viewer` exchanges it for a token and `b152.x-paired` verifies the profile.
   Polling after use gets 404 versus an authenticated 200. The fixture never attempts a second exchange.
2. Reading the other profile by ID in either direction gets 404 versus 200. Viewer can read
   the main profile's portrait on both. Member gets 404 versus 200. Both reject Viewer's attempt
   to write count 13 for the main profile (403). Its count stays zero.
3. Viewer can open the first episode. Limit Viewer to Movies. Both list one library, two
   movies and serve Alpha's poster, while the episode gets 404. Member can still open the episode.
   Remove Movies too. Both the movie and its poster get 404 on the same Viewer token.
4. Viewer logs out. The old token gets 401 on Me and the main token still works. A second
   password sign-in for the main user succeeds. Changing the password through the legacy route
   leaves the caller and Member signed in and invalidates that second token on both servers.
   A fresh login with the new password succeeds. [Connected players](#sessions-and-remote-control)
   cover the modern change route and socket closure.

### Server responses

The [system cases](../tools/jellyfin/expected/system.jsonl) compare Jellyfin 12.4 with
[Bosh’s app API](../specs/jellyfin.md#reaching-it). They check the following details.

- **Ping and branding.** GET and POST return the quoted JSON string `"Jellyfin Server"`
  and `application/json; charset=utf-8` with no Accept header, a wildcard, JSON, plain text,
  XML or a preference for plain text over JSON (`b140`, `b141`). Both servers omit unset
  branding strings, disable the splash screen and serve empty UTF-8 CSS on both paths.
- **Endpoint.** On loopback both flags are true. A second server trusts only the loopback
  proxy. It accepts synthetic client addresses through that listener. The same address
  gives both flags again. Another loopback address or a LAN device gets only `IsInNetwork`.
  A remote address gets neither, even with an extra loopback address on the left of the chain.
  [Bosh’s proxy rules](../specs/remote.md#named-proxies) explain two differences. With no
  client address from a trusted proxy, Bosh reports both false (`b142.x-no-client`).
  An untrusted loopback peer sending forwarding headers stays local but counts as away
  (`b142.x-untrusted`). Jellyfin reports both true in these two cases.
- **Server info.** Both give a name, ID, version and product. The signed-in replies
  advertise the port used and the stable Cast receiver. The test checks for host details
  without recording addresses, names or paths. Bosh omits the local address and paths,
  offers no self-restart and lists only the stable receiver. Jellyfin on this host also
  offers a test receiver and self-restart. Addresses, paths and host capabilities can vary.
- **Languages.** Bosh lists 183 two-letter languages, with the terminology code first
  (`fra` before `fre`). The pinned list has 494 entries here. Its 185 distinct two-letter
  codes include `bh` and `ze`, which Bosh’s catalog doesn’t map. Other entries include
  regional variants and languages without a two-letter code. English display names can
  differ. The probe checks counts, French code order and Abkhazian (`b150`).
- **Capabilities.** Both disable the fallback font. The encoding route returns one field versus 46. Bosh withholds other encoding settings
  and doesn’t offer plugins or packages. This installation of Jellyfin lists
  six plugins and the one test package from a loopback manifest. Neither has a group.
  The empty list doesn’t test joining or starting one.
- **SyncPlay.** The [new cases](jellyfin-endpoints.md#joining-playback) bring the inventory to
  183 operations on 146 paths. Check the two UTC timestamps and a missing group.
  With no player socket, Bosh refuses Join and playback requests with 409.
  Jellyfin acknowledges these requests with 204. Read the list again to check it stays empty.
  On reconnect (`b119.x-reconnected`), check Bosh sends `NotInGroup` with an empty group id
  and no payload. The next Stop must still reach only the selected socket (`b123.x-reconnected`).
  Both forms of DisplayHome with a missing session (`b124` and `b125`) return 404 on Bosh
  and 400 on Jellyfin. Bosh looks up the session before checking the command.
  Run `cargo test -p jellyfin --test it groups::syncplay` for the socket, playback and
  timing checks against Bosh. [CLI-37](../specs/hand-checks.md#clients) covers real clients.

For [bitrate tests](../tools/jellyfin/expected/media.jsonl) (`b86`), compare both the byte
count and Content-Length. Omission gives 102,400 bytes on Bosh and 131,072 on Jellyfin.
A request for 100 gives 100 and 128. At 9,999,999, 10,000,000 and 10,000,001 bytes,
Bosh sends the exact size up to its 10,000,000-byte cap. Jellyfin sends a 16,777,216-byte
buffer for all three. The valid input range is 1 through 100,000,000. Both use the first value for repeated sizes and return 400 with
a `size` error for blank, zero, negative, fractional, nonnumeric and out-of-range values.

### Libraries and lists

Compare the [initial browse](../tools/jellyfin/expected/browse.jsonl) with
[navigation after edits](../tools/jellyfin/expected/navigation.jsonl). The probes follow the
folder IDs from the root into each list view and compare them with the ancestors.

- **Views.** Both servers offer Movies for grouping throughout. Jellyfin lists an empty
  Playlists folder at the root and in media folders, then adds a separate per-user Playlists
  view when a playlist is available. Bosh uses one folder in all three places and lists it
  only for a profile with playlists. The owner previously excluded Movies from Home in
  `b164`. Jellyfin omits it from UserViews until asked for `IncludeHidden=true`.
  Bosh keeps the profile's libraries in order ahead of its list views. Media folders are
  alphabetical. A member gets only their own visible folders there on Bosh and 403 on Jellyfin.
- **Ancestors.** Alpha stays in Movies after joining a collection and playlist. A list leads
  back to its parent folder. Bosh stops there. Jellyfin adds a `UserRootFolder` above Movies
  and Collections and an `AggregateFolder` above Playlists. Bosh has no corresponding
  directories to browse. It omits their IDs and disk paths. The member gets 404 for the
  private playlist's ancestors and, after losing library access, the collection's too.
- **Creation.** The [library fixture](../tools/jellyfin/expected/collection_libraries.jsonl)
  starts with no libraries, then adds Movies and Shorts. With Movies alone, both servers
  create an empty collection for the administrator with just a name (`b51.x-one`).
  With zero or two libraries, Bosh returns 400 because each collection needs one library.
  Jellyfin returns 200 and uses its own Collections folder. Both accept an explicit Shorts
  parent. Bosh's native listing checks each library, the managing app and that rejected
  requests created nothing.
- **Invalid or unauthorized requests.** With Movies alone, Bosh returns 400 for blank
  `ids`, blank `parentId`, an unknown parent or `ids=invalid`. Jellyfin accepts the first
  three and returns 500 for the last. Bosh also rejects an unknown parent when Beta could
  supply a library. Both servers refuse a member's empty collection with 403 before and
  after the member loses library access.
- **Empty collections.** Both servers list Empty before Pair in `b26.x-open-boxsets`.
  The administrator opens Empty, adds Beta and removes it. The reads show zero, one
  and zero titles. Check the folder order before these edits because Jellyfin can keep
  Beta's year on the collection after removal.
- **Order.** The [edit cases](../tools/jellyfin/expected/lists.jsonl) start Pair with Alpha,
  add Beta and remove Beta. The member's create, add and remove all get 403 and leave
  Pair alone. With Beta and Alpha in that order and Movies as the parent (`b26.x-reverse`),
  Bosh keeps the manual order. Jellyfin returns Alpha first. Both show Beta then Alpha
  immediately after moving Alpha to index 1 in the playlist. After replacement with Beta,
  Alpha, Beta, Bosh gives each occurrence its own ID. Removing the last one leaves Beta,
  Alpha. Jellyfin uses the movie ID for both copies and removes both.
- **Rename.** [#1106](https://github.com/sibartlett/bosh/pull/1106) saw an intermittent
  name difference in `b28.x-renamed`. Jellyfin's
  [playlist manager](https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Emby.Server.Implementations/Playlists/PlaylistManager.cs#L604-L638)
  queues a metadata refresh while replacing entries, before saving the new name.
  In 60 local trials (30 with and 30 without waiting for initial duration), the name
  was correct immediately, 100 ms later and after a scan. The cause remains unconfirmed.
  The comparison waits for the initial duration on creation, then checks the very first
  name and entries after the combined rename and replacement. It checks both again after
  a new scan completes on each server. Neither read retries a stale name. Duration
  can lag behind the entries and is outside these assertions.
  In JF17, 30 more private playlists per server started with Alpha. We alternated
  replacing it with Alpha alone or Beta then Alpha while renaming. On Jellyfin 12.4,
  16 trials waited for the initial duration and 14 didn't. All 30 first item reads
  and all 30 post-scan reads per server had the new name. At each step the entry
  list and saved `ItemIds` matched the requested order, the owner retained edit
  access, shares were empty and another user got 404 for the playlist and its entries.
  This leaves the original observation unexplained.
- **Sharing.** In the [access cases](../tools/jellyfin/expected/access.jsonl), the member
  cannot rename, replace, append, move or remove entries. The owner's share attempt gets
  400 on Bosh and 500 on Jellyfin. When asked for the member's share, Jellyfin returns
  the **owner's** ID with 200. Bosh returns 404. Both keep the owner's edit rights, entries
  and empty share list. The member still gets 404 on reads and append. Removing the share
  returns 204 versus 404. Only Jellyfin creates Public, and only that separate playlist
  appears in the member's playlist search there.

The paired fixture has no provider box sets or smart lists. Rust tests cover box set navigation.
The [CLI-18 hand check](../specs/hand-checks.md) in Swiftfin and Infuse remains separate.

### Watch history

[Watch history](../tools/jellyfin/watch_history.py) uses a separate pair of servers with the same
movies and a season of two episodes. Run `python3 tools/jellyfin/compare.py --show watch_history`
to see the [paired results](../tools/jellyfin/expected/watch_history.jsonl). Each report includes a
fresh read of the item's `UserData` and a membership check in `/UserItems/Resume`. Generated dates
within three minutes read as `now`. Explicit dates keep all seven fractional digits.

For the 600-second movie, `bare` omits the play session ID and `named` uses the ID from a new
PlaybackInfo request. Labels give milliseconds. Each trial clears the movie, starts at zero,
reports progress, pings, stops twice, sends late progress at 120 seconds and stops again.
Live sessions get more than a second between start and progress so Bosh can record the seek.
The separate `retry` trials repeat start and progress too. Both servers keep the count on repeated
stops. Repeating start makes Jellyfin count twice even with the same ID. Bosh counts once at the end.
In all 12 bare trials both servers reject the ping with 400. Both return 204 with the playback
ID. Neither ping changes the history or Resume result from the preceding progress report.

| Stop time | Bosh | Jellyfin 12.4 |
| --- | --- | --- |
| 29.999 s | No position, count 0 | No position, count 1 |
| 30 through 59.999 s, including 45 s | No position, count 0 | Resume, count 1 |
| 60 through 539.999 s, including 120 s | Resume, count 0 | Resume, count 1 |
| 540 s | Played, count 1 | Resume, count 1 |
| 540.001 and 545 s | Played, count 1 | Played, count 1 |

The rapid seek trial reads history and Resume immediately after starting and again after a
120-second seek. Both reports and their reads must finish within one second. The seek returns
204 on both, but Bosh still shows zero and no Resume entry. Jellyfin already shows 120 seconds
and Resume membership. After 1.05 seconds a new seek to 180 seconds appears on both and survives
stop (`b80.x-within-second`, `b80.x-after-second`). Bosh [coalesces same-state reports](../crates/playback/src/sessions/reports.rs)
within one second. No failed or stale read is retried. This brackets the interval without claiming
to hit exactly 1,000 ms.

The series check imports count 7 and `Played=true` on the series alone. Both servers still show
it as unplayed. After marking episode 1, both offer episode 2 next. Two dated series marks and
two dated season marks take the episode counts from 1 and 0 to 5 and 4 on both episode lists
(`/Items` and `/Shows/{id}/Episodes`). Bosh's direct reads agree throughout. Jellyfin's direct
reads stay at 1 and 0, even after a series clear leaves both lists at 0 and 0. After a fresh process
starts on each database, every read shows both episodes cleared. The earlier disagreement was
temporary. A separate movie import survives the same restart with count 9, date
`2021-02-03T04:05:06.1234567Z` and position 450,000,001 ticks.

The remaining writes check each kind of item separately. A folder mark affects its episodes and
leaves its own imported fields alone. After both episodes have been watched, playing the first one
partway puts it in Resume. Jellyfin can include its series and season too. Bosh lists playable titles.
After finishing episode 1 again, Bosh offers episode 2 by default, as in the web client. Jellyfin
requires `EnableRewatching=true`. With the flag set explicitly, both servers agree.

### Sessions and remote control

The [connected players](../tools/jellyfin/session_events.py) use fresh servers so changing the
password leaves the other fixtures alone. Run `python3 tools/jellyfin/compare.py --show sessions`
to check the [results](../tools/jellyfin/expected/sessions.jsonl). The original `b136` checks
an HTTP upgrade. The two capability readbacks before opening a socket
(`b119.x-query`, `b119.x-full`) show media control false on Bosh and true on Jellyfin.
Bosh requires a connected player. The other 56 cases use a remote, two players on its
profile (screen and second) and a third on a separate member account. Bun opens the sockets with a sign-in header.
A keep-alive reply on each connection separates one command's frames from the next.

- **Lists and subscriptions.** The second player reports capabilities by query and the screen
  by JSON. Both take messages. At first only the screen reports volume control and remote browsing.
  Both servers list those capabilities. After `SessionsStart`, the screen's
  capability update triggers a list. The member sees only its own session on both servers.
  Bosh restricts even the administrator to the same account. Jellyfin shows the administrator
  the member as well. After `SessionsStop`, the players see no more lists during playback.
  Marking Alpha as a favorite sends `UserDataChanged` to both players on the remote's profile.
- **Playback.** A blank or body-only play ID gets 400. An unknown ID and the current ID get
  204. The screen stays paused on Alpha at four seconds. Only the screen gets PlayNow at nine
  seconds, Pause, Seek to four seconds, Unpause, volume 35 and the four-second message.
  Requests from the member to stop, message or browse on the screen deliver nothing (404 on
  Bosh, 403 on Jellyfin).
- **Viewing.** Omitting the item ID, name or type, leaving the name blank or giving an invalid
  type gets 400. A complete request for an absent session gets 404. Both servers return 204
  and deliver `DisplayContent` with Alpha's ID, name and type to the screen alone
  (`b127.x-complete`), including after reconnect. With a stale name and type, Jellyfin forwards
  the supplied values. Bosh sends the current name and type. Jellyfin also forwards a missing
  ID, sends to the second player without browse support and keeps sending after the screen
  withdraws browsing or media control. Bosh returns 404 for missing items or targets
  and for a player without media control. It returns 400 for an unsupported command,
  `System/GoHome` or adding or removing a session user. Jellyfin sends GoHome and accepts both user requests.
- **Access changes.** A second remote on the member's profile can open Alpha on the member's
  player. After removing library access, check that both member sign-ins list no movies.
  Jellyfin still sends Alpha to that player at the request of either remote. Bosh refuses both
  with 404. The member still can't control the administrator's player. For these requests
  `delivery` checks the commands on every connected socket and `metadata` checks for the
  movie ID or title in the HTTP body. The [Rust tests](../crates/jellyfin/tests/it/remote.rs)
  also check separate profiles of one account, which can't control each other (403).
  They keep two sockets on one sign-in and check that only the newest gets the command.
  The paired test closes the first connection before reconnecting.
- **Sign-ins.** The screen reconnects with the same session ID and receives Stop. It signs out.
  Changing the password from the remote revokes the second player's token. Each affected
  session disappears, the socket closes (4401 on Bosh, 1000 on Jellyfin), and the old token
  fails on `/Users/Me` (401) and a fresh socket upgrade (401 on Bosh, 403 on Jellyfin).

Delivery here means a socket received the command. [#486](https://github.com/sibartlett/bosh/issues/486)
still needs the Moonfin and Swiftfin device menu, playback, queue, cross-app controls, messages,
reconnect, sign-out and second-account checks. See also [CLI-13](../specs/hand-checks.md) for
stopping a real player from Activity.

#### Event recovery

From the repository root, run the Bosh checks with disposable accounts and media.

```sh
cargo test -p jellyfin --lib forwarder_lag
cargo test -p jellyfin --test it remote::recovery
```

The first check isolates the forwarder. After 257 changes it sends one request to catch up.
Forwarding the last 256 instead can overflow the socket's own buffer and mask the lost event.
The [socket tests](../crates/jellyfin/tests/it/remote/recovery.rs) check the resulting
`LibraryChanged` and `UserDataChanged` frames and read the collections, views and watch
state back over the API. They make individual SQLite reads fail, including the lookup
immediately after adding a title to a collection and the library list at the end of a scan
with no counted change. The test clock controls retries through a sustained failure.

Only connected apps with current access should get the update. Two apps on one profile
get its latest mark once each. A different account gets none. The tests also change viewing
limits, disconnect, sign out and replace credentials while a retry is pending. A new
connection starts from the current counters. Refresh the library and collection lists,
favorites, played marks and resume positions after reconnecting. These Bosh tests add
no cases to the historical paired comparison.

### Playback profiles

JF24 (#1134) adds 136 cases for a total of 1,560 on the same 169 operations.
Of these, 117 differ on status and 567 on other fields at the same status.
The new [movie requests](../tools/jellyfin/expected/playback_users.jsonl)
and [channel requests](../tools/jellyfin/expected/live.jsonl) are named `x-profile-…`.
The [inputs](../tools/jellyfin/playback_users.py) use an administrator and a member
on separate accounts. Before the fix, Bosh issued a play ID and source to the
member for another user and even for a malformed ID. Jellyfin gave 403 and 400.

- Both methods read the first query value. A blank first value leaves POST to use the
  body, while a zero UUID selects the caller even with another user in the body.
  The last body field wins across spellings. An invalid user ID anywhere in the body
  gives 400 even if the query names the caller. GET ignores the body.
- The administrator asks about the member, then starts, reports 123 seconds and stops.
  Both servers list the administrator as the player and save that position only for
  the administrator. Bosh counts zero plays and Jellyfin one, as in
  [watch history](#watch-history). With the member’s movie library removed, both
  return 404 even for the administrator. With conversion and remuxing disabled,
  both advertise only direct play.
- **Differences kept under #1092 (I1).** For an administrator naming an unknown
  user without a device profile, Jellyfin returns a source on GET and POST. With a
  device profile it returns 404. Bosh always returns 404 because it cannot check
  that user’s limits. When the member cannot watch Live TV, Jellyfin still returns
  a channel source to the administrator on both methods. Bosh gives 404 before tuning.
  With direct play and video copy off and conversion forbidden, Jellyfin gives a play
  ID and one source with all three playback flags false. Bosh returns
  `NoCompatibleStream` with no play or source. Neither gives a conversion URL.

### Playing a movie

[Media delivery](../tools/jellyfin/delivery.py) uses separate servers so its playback sessions and scan
can't change the other checks. It builds a ten-minute MKV with moving pictures, stereo and mono sound,
embedded and external subtitles and named chapters. The comparison follows the returned HLS, subtitle
and seek preview links without a sign-in header. It compares the first H.264 picture with the original
to tell a remux from a conversion, probes a segment halfway through and checks the selected audio by
channel count. Range checks compare the bytes with the local file.

The [paired media results](../tools/jellyfin/expected/media.jsonl) distinguish what the player gets
from the capabilities in the response.

- **Sources and ranges.** Alpha's MP4 has the same duration and tracks. Bosh gives the source
  its own ID, only the filename and `mp4`. Jellyfin uses the item ID, full path and
  `mov,mp4,m4a,3gp,3g2,mj2`. The MKV tests check mixed-case, open and suffix ranges (206),
  a start past the end (416 with range headers) and reversed bounds (200). Download HEAD
  works only on Bosh, as do both subtitle HEADs.
- **Selection.** Both honor a query override to stereo, a file-only device and the bitrate
  override. An absent source produces 200 with `NoCompatibleStream` and no session. Both
  deliver mono on the requested remux and conversion paths. An invalid `missing.ts` on a
  running playlist gets 404 versus 400, like a missing key. The first and middle valid
  segments still work.
- **Subtitles.** The fixture delays silent audio by one AAC frame so the file starts at zero
  even with FFmpeg 6. Otherwise both servers shift embedded cues by 23 ms.
  By default Bosh selects none and calls the tracks `srt`. Jellyfin selects
  the external track, lists it first and calls them `subrip`. Explicit embedded and external
  selections return the expected WebVTT cues on both. Starting at five seconds either shifts
  the remaining cue to 1–4 seconds or preserves 6–9 when asked. Track 99 gets 404 versus 500.
- **Previews and markers.** Only Bosh returns the bare 320-wide playlist. With previews
  generated, both serve first and last JPEG sheets and return 404 past the end. Bosh uses
  2-second intervals (300 thumbnails, three sheets), Jellyfin 10 seconds (60, one sheet).
  Bosh recognizes the 0–10 second intro and 580–600 second credits chapters. Stock Jellyfin
  returns no markers without a provider. A populated provider comparison remains open.

The two players check what still plays after a DELETE and a stop report. The comparison tracks the
original FFmpeg processes and segment files separately, since Jellyfin can serve the same playlist
again. On Linux, it checks both the job’s disk folder and the managed transcoder’s folder in
shared memory. A job can use both. Bosh releases the worker and files before replying.
Jellyfin deletes files after a delay.
The [media cases](../tools/jellyfin/expected/media.jsonl) also try the wrong device, a second sign-in
and another profile with a real play session id. Jellyfin 12.4 stops the job in all three cases.
Bosh keeps it running to protect the other player (decision 346). A matching cancellation
leaves the other worker and stream running. A retry leaves the count, watched flag and position
unchanged from before deletion. Requests for the first master playlist after DELETE and again
after stop get 404 versus 200. The second player's next segments still return 200. A playlist
response alone doesn't establish whether the original conversion survived. A late report leaves 120 seconds
on both, with counts 0 and 4 after the preceding starts (`b17.x-late`).

### Live TV and recordings

[Live TV](../tools/jellyfin/expected/live.jsonl) starts with no tuner. Bosh reports
`IsEnabled: false` until the profile can see a channel. Jellyfin says true even with none.
Both give generic timer defaults with no program or a blank ID (`b104` and `b104.x-blank`).
Both reject an all-zero program ID for defaults with 400 (`b104.x-nil`).
A missing single timer returns JSON null and a missing series timer returns 404 (`b105`, `b110`).
Bosh keeps explicit 400 or 404 replies for bad or unknown program IDs, empty creates,
updates to missing timers and unknown stream tokens where Jellyfin returns 500.

The [tuner fixture](../tools/jellyfin/live.py) starts separate disposable servers. A loopback
M3U playlist and XMLTV guide supply one channel, a movie on now and two episodes with a repeat
of the first. Both servers enable Live TV. The checks read the channel, guide window, programs
by GET and POST, recommendations and individual items. They open the channel with its playback
token, then close it with the returned stream ID and wait for the tuner connection to end.
Bosh clears `RequiresOpening` on the open source. Jellyfin leaves it set. Both require closing.
The program lists also differ in explicit false movie or series flags versus omitted fields.
Channel and recording replies can differ in the presence of a null channel ID or a delete flag.

- **Defaults and permissions.** For a known airing Bosh offers all episodes on any channel.
  Jellyfin selects that channel. It sets `RecordNewOnly` and `SkipEpisodesInLibrary` to false
  for a repeat and true for the other airings. Only Jellyfin marks the repeat with `IsRepeat`.
  A viewer without recording rights can read Jellyfin's defaults, timers and recordings.
  [Bosh hides them](../specs/jellyfin.md#recordings-and-timers-as-built) with 403 for defaults,
  404 for timer details and an empty list for recordings. Both refuse the viewer's
  creates, edits, cancellations and recording deletion.
- **Schedule.** The owner creates a single timer, adds a minute after it, then cancels it.
  Bosh still shows the canceled timer by ID. Jellyfin returns null. A series rule for all
  episodes on that channel gets a minute before each and keeps two. Both schedule the two
  episodes once. Jellyfin also lists the repeat as canceled. Removing the rule clears the schedule.
- **Recording.** Both record the end of the movie from the generated H.264 and AAC feed.
  The comparison checks the finished list and detail, reads the tracks, requests the static
  stream and decodes three video frames from the response with FFmpeg. It deletes the recording
  and checks the list and detail again. Sound output, continuous viewing and playback on
  a device remain untested.

Keep hardware tuners and provider behavior with
[#487](https://github.com/sibartlett/bosh/issues/487) and real Jellyfin clients with
[#486](https://github.com/sibartlett/bosh/issues/486). The fixture doesn't cover connection
conflicts, remote control, offline playback or the [CLI-8 and CLI-9 hand checks](../specs/hand-checks.md).

## Differences to preserve or revisit

The [compatibility spec](../specs/jellyfin.md) explains the rules. The rows below link
[#1092](https://github.com/sibartlett/bosh/issues/1092) to the requests starting in
[cases.py](../tools/jellyfin/cases.py) and their paired outcomes. The B, D, I and U codes refer to
[the audit](jellyfin-audit.md). Use the
[open checks](jellyfin-audit.md#u1-what-still-needs-verification) for unresolved observations and missing fixtures.

| Finding | Regression cases and reason |
| --- | --- |
| I1 | [Playback profiles](#playback-profiles) checks profile selection and limits without handing a session or its progress to another profile. |
| I1 | [Access](../tools/jellyfin/expected/access.jsonl) uses an administrator and a separate member account. The token lists only its own profile. An administrator can write the member’s count of 17 and read it through the legacy route. Favorite, rating and played writes also check both roles and both profiles’ subsequent reads. The member cannot edit the owner’s history or settings. Removing library access hides the movie even from an administrator writing for that member. An app cannot delete the movie. [Browsing](../tools/jellyfin/expected/browse.jsonl) checks omitted paths and filename-only paths. [Pairing](../tools/jellyfin/expected/pairing.jsonl) checks a valid code before and after web approval. |
| I1, U1 | [Sign-in and library limits](#sign-in-and-library-limits) checks profile selection, an independent account, lost access, a completed pairing and password revocation. [Pictures](#populated-items-and-pictures) checks the server's bounded size choices and private caching. |
| B5, I2 | [Libraries and lists](#libraries-and-lists) covers the ancestor chain, library ownership, manager-only writes, duplicate entries and the second account’s reads and edits after a share attempt. |
| I3 | [Settings](../tools/jellyfin/expected/settings.jsonl) checks saved autoplay and display preferences separately from ignored audio defaults and exclusions. [Account](../tools/jellyfin/expected/account.jsonl) reads preferences after fresh sign-ins. [System](../tools/jellyfin/expected/system.jsonl) checks the one allowed encoding field and empty plugin, package and SyncPlay lists. A loopback manifest supplies Jellyfin with one synthetic package so the result is independent of a public catalog. Both artist lists are empty in this movie fixture. Keep the GET pairing alias and the download and subtitle HEADs. |
| D1 | [Playback](../tools/jellyfin/expected/playback.jsonl) starts a separate sign-in for each threshold so an earlier viewing cannot suppress a play. The [watch history cases](#watch-history) check both sides of the first-minute and 90% boundaries shared with Bosh’s own clients. [Explicit imports](../tools/jellyfin/expected/history.jsonl) keep their counts and dates independently. |
| D2 | [Playing a movie](#playing-a-movie) checks cancellation against both workers, history and the other player. [Sessions](#sessions-and-remote-control) checks capability, account and profile limits on browsing, system commands and additional users. |
| B7, U1 | [Live TV](#live-tv-and-recordings) limits recording operations to permitted profiles and retains the existing scheduling defaults and cancellation history. |
| D3, U1 | [Bitrate tests](#server-responses) check exact positive sizes, the response cap and validation errors. Missing subtitle tracks and [invalid live requests](../tools/jellyfin/expected/live.jsonl) keep explicit client errors where Jellyfin can return 500. |

On both configuration paths (`b163`, `b164`), fresh sign-ins read each change to autoplay,
audio and subtitle languages, subtitle mode and library order. Member retains separate defaults.
Bosh starts with English and Smart in this setup, prefers profile language over the default track
and leaves exclusions empty. Jellyfin starts with Default subtitles, keeps the default-track
flag true and remembers the excluded Movies view. See [settings apps save](../specs/jellyfin.md#settings-apps-save).

[Decisions 345–349](https://github.com/sibartlett/bosh/issues/492#issuecomment-8114858811) retain D1.
Decision 347 replaces the original I3 display preference result. Both servers keep the sort and custom
values by user, client and ID. Bosh keeps the literal ID for Home Assistant and returns only the saved
custom keys. In `b156.x-replaced`, Jellyfin keeps a Home section omitted from the next write. Bosh
replaces the whole set without changing its own Home. The `x-order` and `x-nested` writes fail on both
servers. Only Bosh rejects the 4,097-byte value in `x-large`. Each read checks what survived. A member
asking for the owner's preferences gets 404 on Bosh and 403 on Jellyfin.

Bosh treats the client and preference ID as case-sensitive and limits each to 64 characters. Bosh allows
256 sets per profile, 32 KiB per set, 128 custom entries, 128 bytes per key or sort name and
4,096 bytes per string value. Empty writes free the set. The [Bosh integration tests](../crates/jellyfin/tests/it/jellyfin_web.rs) also check the
[storage limits](../specs/jellyfin.md#settings-apps-save), replacement at capacity and clearing
a set. Those checks are separate from the paired 4,097-byte rejection.

Decision 348 enables [remote browsing](#sessions-and-remote-control) within Bosh's existing
control and visibility rules. Decision 349 lets a manager omit both the parent and initial titles
when exactly one library qualifies. Keep the [library and list checks](#libraries-and-lists)
for the other cases.
