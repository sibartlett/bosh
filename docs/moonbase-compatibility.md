# Moonbase compatibility with Moonfin Web 3.2.0

**Bosh now enables [authenticated discovery](../specs/jellyfin.md#moonbase-settings)
by default.** The JF23 results below describe the earlier build, when
Bosh returned 404 for Ping. Moonfin can send a full settings upload,
including personal keys. Bosh now [syncs personal TMDB and MDBList
keys automatically](moonfin-settings.md#jf30-personal-credentials).
Use HTTPS with a trusted server. A reverse proxy that terminates TLS
can also read the request body.

The [Bosh browser check](moonbase.md#reproduce-it) now uses real discovery.
In Moonfin Web 3.2.0 a fresh profile got 200 for Ping, 404 for desktop
settings and 200 for similar titles. It made no settings upload and
opened no stream. With saved settings, the clock and autoplay applied.
A second device changed and reset the clock. Web followed both updates.
The browser blocked settings writes throughout. A manual save included
both synthetic keys and still appeared to succeed after it was blocked.

[JF23](https://github.com/sibartlett/bosh/issues/1133) tested Bosh 0.0.0 at
[ae954974f](https://github.com/sibartlett/bosh/commit/ae954974fef8430cfa4e1cb97d86cdb5e95a3299)
and [Jellyfin 12.4](https://github.com/jellyfin/jellyfin/tree/83d0d0e7f76e23e2e085c8ff67d28b772d35967d)
on December 29, 2026. Each server started with new accounts and generated
media. Three further Jellyfin runs used Moonbase 3.2.0.0, first with a
fresh configuration, then with defaults and messages, then with sync off.

## What the release did

The [browser checks](../tools/jellyfin/moonbase_web.py) use Moonfin Web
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

## What the controls establish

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

## Repeat and interpret the checks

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
All 377 Jellyfin tests and 63 tool tests passed. Each complete Moonbase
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

[JF26](https://github.com/sibartlett/bosh/issues/1150) tracks the three
release gaps for the next relevant client fix.

- **High priority for settings sync.** JF30 supersedes the proposal to
  keep keys local. Recheck the [unflagged controls](moonbase.md#what-a-successful-ping-means),
  including external rows and legacy notification settings. Minimal Ping
  still unlocked My Rating and order. No external service was configured.
- **Medium priority for settings sync.** Require a failed settings save
  to show an error. Compare the confirmation with a second device's read.
- **Medium priority before announcements.** Recheck expiry in an open app. Require
  an approved source and audience. Keep avatars off independently pending
  a pack and upload policy.
- **Native apps and hardware remain untested.** Run [CLI-34 and CLI-35](../specs/hand-checks.md#clients)
  for phone, desktop and TV. Device settings selected in Web are still Web.
  [Native polling](moonbase.md#similar-titles-and-download-progress-on-bosh)
  waits on an empty list and stops on error according to the release source.
  No native progress display or time estimate was observed. The positive
  Bosh conversion case remains with [JF25b](https://github.com/sibartlett/bosh/issues/1143).
  Keep CLI-31 through CLI-33 for household players, Swiftfin, Infuse and
  Home Assistant recovery.
