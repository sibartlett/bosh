# Moonbase compatibility with Moonfin Web 3.2.0

## JF25b download replay

On December 29, 2026 the [paired probe](moonbase.md#similar-titles-and-download-progress-on-bosh)
used the native Moonfin 3.2.0 request with disposable sign-ins and generated
media over loopback. In one run on macOS, Bosh returned the first byte
after 0.53 seconds and finished after 29 seconds. FFmpeg decoded the whole
file. Calling the release's [MP4 reader](https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/util/mp4_duration.dart)
with Dart 3.14.5 gave 600.023220 seconds for the 600-second source.
To repeat, keep the fixture's `converted.mp4` outside the temporary
directory before teardown and call `await readMp4Duration(File(path))`
from a Dart script importing that file's reader and `dart:io`.

The [router tests](../crates/jellyfin/tests/it/apps/progressive.rs)
cover the four budgets, sign-in and device isolation, watch history and
failure during delivery. The [queue tests](TRANSCODER.md#checking-progressive-conversion)
exercise preemption, restarts and independent readers. These results
supersede JF23's original-only result for the native request. Released
Web still hands Original to the browser. No native app ran. Offline
playback, cancellation and visible time estimates remain
[CLI-35](../specs/hand-checks.md#clients).

## JF32 combined check

[JF32](https://github.com/sibartlett/bosh/issues/1158) tested Bosh 0.0.0
at [b091a7679](https://github.com/sibartlett/bosh/commit/b091a767971254cdd4c0638f1bf0833234da0b4a)
on December 29, 2026, after #1161 through #1164. **Bosh enables
[authenticated discovery](../specs/jellyfin.md#moonbase-settings) and
automatically syncs personal TMDB and MDBList keys with settings.**
Any app signed in to that profile can read them. Use HTTPS and trust
both the server and any proxy that terminates TLS.

### Released clients

Moonfin Web 3.2.0 build 30000170 ran in Chrome on one Mac. Desktop,
Mobile and TV below are settings targets in that browser. All runs
used new accounts, generated movies and loopback traffic only.

| Server | First sign-in and browsing |
| --- | --- |
| Bosh | Ping returned 200. With no saved preferences the desktop read returned 404. Web opened Alpha, asked for similar titles and made no settings upload or stream request. No messages or pack pictures. |
| Plain Jellyfin 12.4 | Ping returned 404. Web opened Alpha without Moonbase settings or recommendations. |
| Jellyfin with Moonbase 3.2.0.0 | A fresh install gave 200 for Ping and 404 for desktop settings. Web requested messages and similar titles. With defaults it read settings, opened the stream and posted a full desktop profile automatically. That clean upload contained no keys. With sync disabled Web skipped settings. Direct settings requests returned 503. |

On Bosh, plain Jellyfin and the plugin with defaults, Web switched to a
restricted account, back and away again. The settled restricted Home
showed neither movie. On the plugin the restricted user saw no staff
notice. The open inbox still retained an expired message until another
change arrived. A fresh authenticated read had already dropped it.

In a separate Bosh switch run, Web pulled both keys saved for the main
profile on another device. Both markers appeared under that user's local
preferences on each visit and neither appeared under the restricted
user's preferences. This checks settled, online state.

Separate [playback runs](jellyfin-clients.md#what-the-players-did) used
Bosh, plain Jellyfin and the **fresh** plugin. Quick Connect, reopening,
external subtitles, pause, volume, mute, seek, play, integration reload,
stop, resume and sign-out worked on all three. The video element advanced
and the session disappeared after logout. Bosh refused cross-profile
control. Adding the restricted account to Home Assistant reproduced
[#486](https://github.com/sibartlett/bosh/issues/486) on all three.
The integration changed identity despite reporting a duplicate. Reload
restored the original player.

### Blocked uploads and simulated failures

The [Web check](../tools/jellyfin/moonbase_web.py) pairs Viewer on Bosh
with the clock and autoplay saved globally. It seeds two synthetic keys
in that user's local preferences and reopens Web. Ping, resolved reads
and events come from Bosh. A second sign-in changes the desktop clock
and clears the override. Web follows both changes. After a full reset
on that sign-in, Web gets 404 and retains both local keys. The fixture
restores just the two global preferences before testing the controls.

| Action in Web | Observed result |
| --- | --- |
| Turn local sync off on each of Desktop, Global, Mobile and TV | Save disappeared. No settings write in the next two seconds. |
| Turn sync back on for each target | Each forced push included both keys. The browser blocked all four. |
| Choose Save on Desktop | Aborting the request still produced a success message. |
| Load Global, Mobile or TV and choose Save | The inherited choices loaded. An injected HTTP 503 still produced a success message for each target. |
| Reset TV | Aborting the reset produced a visible failure. |

All four explicit saves included both markers. After each failure the
second sign-in still read just the inherited values. No marker-bearing
browser write reached Bosh. A confirmation alone cannot verify a save.

### Direct requests and provider fixtures

- After closing Web, replay its Desktop Save against Bosh. Another
  sign-in for Viewer reads both keys with `Cache-Control: private, no-store`,
  plus appearance, Home, autoplay and subtitle settings. Raw settings,
  Ping and Defaults omit the markers. The main profile cannot read
  Viewer's settings, even by naming Viewer. Another account gets no
  change event. The plugin also returns a personal Seerr key in its
  separate direct test. Bosh discards it.
- Reset Desktop. Only the two global choices remain. Save again, reset
  everything and get 404. Replay the **previously blocked push** from
  enabling sync as a new request. Both keys return. This was a direct
  replay. We saw no spontaneous restore in Web.
  Signing out invalidates the read. Logout and password change each end
  Bosh stream delivery. The plugin still delivers an event on an already
  open stream after logout.
- With personal keys saved and no server connection, Bosh still reports
  the provider flags off. Details and Popular Movies return 503.
  [Router tests](../crates/jellyfin/tests/it/apps/moonbase_tmdb.rs)
  use a separate loopback TMDB fixture with its own key. They cover ten
  metadata reads, retrying empty reviews in English, private images,
  cached reads after access changes and revocation during a request.
  Throttling, malformed data and connection failures give 429, 502
  and 503 respectively. No live provider was contacted.
- [Row replays](../crates/jellyfin/tests/it/apps/moonbase_tmdb/rows.rs)
  cover 14 charts, ten direct presets, lists and movie collections.
  Changing profile, region or language keeps cached rows separate.
  Loss of access gives an empty row even during refresh. Empty results
  replace previous cards. A deleted list stays gone after refresh.
  [Credential tests](../crates/jellyfin/tests/it/apps/moonbase/credentials.rs)
  cover sealed storage, reset races, trace output, profile deletion
  and revocation. The fixture keeps Viewer's keys until shutdown and
  checks the database, its side files, logs and server output for
  plaintext markers before discarding the data directory.
- In a separate [controlled Web run](moonbase.md#external-rows),
  substituted Ping flags and row responses enabled Popular Movies with
  either the server flag or a local TMDB key. Web requested the custom
  list even with neither and still opened Home after its 503. Enabling
  the shared switch with both local keys added Anime **and JustWatch**.
  Bosh leaves that switch off. With the TMDB flag on, Since You Watched
  and More Like This requested 100 and 20 similar items for the signed-in
  user. Replacing the details answer with an empty result or 404 still
  showed Beta through Web's local fallback.

### Repeat JF32

1. From the repository root follow [Reproduce it](moonbase.md#reproduce-it).
   Verify the pinned archives and Jellyfin checkout there. Use a fresh
   scratch directory and keep raw data, browser state and logs private.
   The host was macOS 27.2.1 on Apple silicon with Chrome 159.0.8154.113,
   Python 3.14.7, Playwright 1.66.1, Caddy 2.11.9, .NET SDK 10.0.403
   and FFmpeg 9.0.2. Unset `BOSH_TMDB_KEY` before building. Expect five
   server passes and `COMPLETE` per run.
2. For the separate switch control, repeat
   [running](../tools/jellyfin/moonbase_switch.py) in a new Bosh fixture.
   Before pairing, save both Web markers and the clock on the main user's
   Desktop via the direct client. Keep the member's autoplay preference.
   Use the same isolated browser and compare only whether the two local
   preferences scoped to the current server and user match the markers
   after each Home settles. Discard this fixture. For the four chart
   controls follow [External rows](moonbase.md#external-rows).
3. Run the [client commands](jellyfin-clients.md#repeat-the-run) in
   separate processes with Home Assistant Core 2026.12.3 and
   jellyfin-apiclient-python 1.21.0. After building, wrap each Python
   invocation in the same loopback sandbox as the Moonbase harness.
   For the third process repeat `--jellyfin` with the fresh plugin
   installed before startup. In a scratch copy of
   [clients.py](../tools/jellyfin/clients.py), import `install` from
   `moonbase` inside `main` and pass
   `prepare=lambda folder: install(folder, plugin, "fresh")` to
   `server`, where `plugin` is the verified archive as a `Path`.
   Set `PYTHONPATH` to the repo's `tools/jellyfin`. Expect `COMPLETE`
   from each process.
4. Run `cargo test --locked -p jellyfin`,
   `python3 -m unittest discover -s tools/jellyfin` and
   `python3 tools/jellyfin/compare.py --routes`. All 417 Rust tests
   and 69 Python tests passed. The inventory covers 25 Moonbase
   registrations separately from 169 standard operations on 132 paths.
   Repeat the [source inventory](moonfin-settings.md#reproduce-the-inventory)
   against both pinned checkouts. It matched.
5. Run the [standard comparison](jellyfin-comparison.md) separately.
   Use the prebuilt binaries inside the loopback sandbox with the
   [same worker listing](#repeat-and-interpret-the-checks) as JF23.
   Expect two clean runs with all 1,560 expectations unchanged.

## JF23 historical results

The following sections through the JF23 client runs describe the earlier
build with discovery closed. The current checks above supersede its
Ping, settings and key handling results.

[JF23](https://github.com/sibartlett/bosh/issues/1133) tested Bosh 0.0.0 at
[ae954974f](https://github.com/sibartlett/bosh/commit/ae954974fef8430cfa4e1cb97d86cdb5e95a3299)
and [Jellyfin 12.4](https://github.com/jellyfin/jellyfin/tree/83d0d0e7f76e23e2e085c8ff67d28b772d35967d)
on December 29, 2026. Each server started with new accounts and generated
media. Three further Jellyfin runs used Moonbase 3.2.0.0, first with a
fresh configuration, then with defaults and messages, then with sync off.

### What the release did

The JF23 [browser checks](../tools/jellyfin/moonbase_web.py) use Moonfin Web
3.2.0 build 30000170 from its release archive on all five servers.
Quick Connect, opening Alpha and sign-out worked throughout. Each logout
removed the session. The clean defaults run allowed the automatic settings
upload. The other contexts blocked settings writes, counting attempts
separately from responses.

| Discovery | What happened after sign-in |
| --- | --- |
| Bosh and plain Jellyfin, 404 | No settings pull, upload, stream, messages, avatar requests or Moonbase recommendations. Independent probes such as Pin still ran. |
| Plugin, sync disabled | Ping returned 200 with sync off. Web took the same fallback. Direct settings and Messages requests got 503. |
| Fresh plugin | The desktop read got 404. Web requested messages and similar titles without an upload or stream. |
| Plugin with defaults | The desktop read got 200. Web opened the stream and posted a full profile without a manual save. The clean profile contained no keys. My Rating, collection order and similar requests succeeded. Selecting a pack portrait fetched a thumbnail and full image, then uploaded the image to Jellyfin (204). |

[Running Web](../tools/jellyfin/moonbase_switch.py) also paired the main
user on Bosh, plain Jellyfin and the plugin with defaults. In the same
open app, Add User paired a member without Movies. The two sessions had
the same device ID. Switching back restored the movies. Switching again
removed them. On each restricted Home the release showed Retry Home Rows
and neither film. These checks cover the settled screens while online.

On the plugin, the test enabled the hidden Messages button locally for
both users before switching. The administrator saw Notice and Staff.
The member saw only Notice on both visits. On Bosh and plain Jellyfin
neither messages nor pack images were requested during the switches.
Bosh also [refuses direct access](moonbase.md#messages-and-avatars-on-bosh).

**Expiry gap.** With the inbox open, the fixture edited an existing
synthetic entry to end eight seconds later. Web showed it before the
deadline. A separate authenticated read one second after expiry omitted it.
The open inbox still showed it. Reordering the remaining entries sent
a real change event and the browser dropped the expired entry. No
notification was sent. This checks an open dialog, without restarting
the app or testing a native disk cache.

### What the controls establish

In JF23 a controlled Ping existed only in the browser. Each such context blocks
settings writes before they reach the server. Those checks isolated the effects of discovery.

| Feature | Browser evidence | Direct evidence and limits |
| --- | --- | --- |
| [Settings](moonbase.md#direct-settings-on-bosh) | On Bosh the Viewer profile applied the clock and autoplay choices. A second device overrode the desktop clock, then cleared the override. Web followed both events and retained both local key markers. | On Bosh and the fresh plugin the fixture set desktop, mobile and TV overrides together and reset them separately, then deleted the envelope. Other accounts got no settings or update. Bosh kept only the two Boolean fields. The plugin returned synthetic keys to another device. |
| Reconnect and revocation | On the plugin with local sync off, reload reopened the stream without a desktop pull. Reordering refreshed the feed. | Both servers refused new authenticated reads with expired tokens. An open plugin stream still delivered an invalidation after logout. Bosh stopped delivery after logout and a password change. |
| [My Rating and personal order](moonbase.md#personal-ratings-and-collection-order) | Two profiles on Bosh with controlled Ping and two users on the plugin with real Ping rated, dragged, reopened on distinct browser devices, sorted and filtered. | Loss of access hid ratings on both servers. The plugin still returned and changed the hidden collection order. Bosh refused both with 404 and kept the saved order. |
| [Similar titles](../tools/jellyfin/moonbase_similar_progress.py) | A controlled recommendations flag on Bosh showed Beta under More Like This. After replacing the response with an empty list and then a 404 on separate reloads, Web requested ordinary library candidates and showed Beta each time. | A hidden source gave 404 on Bosh and an empty result on the plugin. Both excluded Beta on request. Plain Jellyfin lacked the route. |
| [Downloads](moonbase.md#similar-titles-and-download-progress-on-bosh) | With real discovery on Bosh, plain Jellyfin and the defaults plugin, choosing Original handed Chrome the generated MP4 byte for byte. Web never polled for a conversion in this flow. | A replay of the native request matched a real plugin encode by play session. A second device saw no job. Bosh served the original with an empty job list even during a separate browser conversion. Plain Jellyfin returned 404 for the poll. |
| Messages and avatars | On the plugin each flag worked with the other off. The messages-only context lacked a picker. The avatar-only context loaded the pack without a feed. | Neither feature is available on Bosh. No public pack, picture write permission or announcement audience was added. |

**Settings save gap.** In the controlled Bosh browser, Viewer opened
Settings Sync and chose Save for Desktop. The blocked request contained
both synthetic key markers. The app reported success even though a
second device found no desktop override. Selecting Mobile and TV in the
same desktop browser loaded the inherited global settings. Blocking the
TV reset produced a visible failure. The automatic upload on the clean
plugin login and this explicit save are separate observations.

### Repeat and interpret the checks

Use the [archive hashes, setup and two runs](moonbase.md#reproduce-it)
and the [separate client commands](jellyfin-clients.md#repeat-the-run).
The host used macOS 27.2.1 on Apple silicon, Chrome 159.0.8154.113,
Playwright 1.66.1, Caddy 2.11.9, Python 3.14.7, .NET SDK 10.0.403 and
FFmpeg 9.0.2. Use disposable accounts and loopback only. Never record
tokens, query strings, server names, messages or settings payloads.

From the repository root run `cargo test --locked -p jellyfin`,
`python3 -m unittest discover -s tools/jellyfin` and
`python3 tools/jellyfin/compare.py --routes`. The JF23 policy test checked that
discovery was closed and every optional flag was false. The inventory counts all 14
Moonbase operations separately from 169 standard operations on 132 paths.
In JF23 all 377 Jellyfin tests and 63 tool tests passed. Each complete Moonbase
run ended with five server passes and `COMPLETE`.

The [standard comparison](jellyfin-comparison.md) runs twice with
`python3 tools/jellyfin/compare.py`. It keeps [the access exceptions](https://github.com/sibartlett/bosh/issues/1092).
The 1,560 unchanged expectations include 117 different statuses, 567
same-status field differences and 876 matching projections. A pass
means both servers gave their expected answers for the measured fields.

For this run the servers were built first with the pinned build command.
The macOS loopback sandbox blocks `ps`. A temporary adapter supplied
[the worker list](../tools/jellyfin/delivery.py) from psutil 7.2.2 instead.
It enumerated only the comparison process's descendants, keeping the
PID and command line of live FFmpeg and bosh-transcoder workers in memory.
The probes and expectations were unchanged. No adapter is needed where
the worker listing already works.

The [client runs](jellyfin-clients.md#what-the-players-did) both reached
`COMPLETE` with Home Assistant Core 2026.12.3 and jellyfin-apiclient-python
1.21.0. Playback, subtitles, pause, volume, seeking, reload, stop, resume
and sign-out worked. Both reproduced the second-account identity change
until reload in [#486](https://github.com/sibartlett/bosh/issues/486).

## Still open

- [#1150](https://github.com/sibartlett/bosh/issues/1150) waits for a
  relevant Moonfin release. Repeat first sign-in, sync off and on, and
  explicit saves for every target. Check whether unsaved changes survive
  failures and whether the client confirms a write only after it succeeds.
  Keep [automatic key sync](moonfin-settings.md#jf30-personal-credentials)
  distinct from when the client decides to upload.
- Also under #1150, recheck [unflagged controls](moonbase.md#what-a-successful-ping-means),
  including legacy notification settings, the local-key warning
  with a working server connection, separate TMDB and JustWatch gates,
  cached lists after access changes and expiry in an open inbox.
  Bosh keeps messages and pack avatars off pending separate decisions
  on the source, audience, packs and uploads.
- [#1121](https://github.com/sibartlett/bosh/issues/1121) retains the
  [native checks](../specs/hand-checks.md#clients). CLI-31 and CLI-34
  cover household players and Moonfin on phone, desktop and TV.
  CLI-32 covers Infuse and CLI-33 covers Home Assistant recovery.
  CLI-35 and [#1143](https://github.com/sibartlett/bosh/issues/1143)
  retain [native downloads and progress](moonbase.md#similar-titles-and-download-progress-on-bosh). No physical device, offline
  switch or native disk cache was tested here.
