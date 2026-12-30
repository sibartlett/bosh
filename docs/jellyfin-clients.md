# Released Jellyfin clients against Bosh

On December 28, 2026 the [client check](../tools/jellyfin/clients.py) ran on macOS 27.2.1,
Apple silicon, with headless Chrome 159.0.8154.113. Bosh 0.0.0 at
`f88cedcef813d50b6ee3ff4005f85031a449f696` advertises 12.4.0. The reference is
[Jellyfin 12.4](https://github.com/jellyfin/jellyfin/tree/83d0d0e7f76e23e2e085c8ff67d28b772d35967d).
These results are separate from the [HTTP and socket comparison](jellyfin-comparison.md).
No physical device ran these checks. See the separate [Moonbase results](moonbase-compatibility.md)
for the combined server recheck, plugin discovery, settings and other extensions.

| Client | Observed | Still open |
| --- | --- | --- |
| [Moonfin Web 3.2.0](https://github.com/Moonfin-Client/Moonfin-Core/releases/tag/3.2.0), build 30000170 | The released browser client finds its own server, pairs, reopens, browses Movies, plays an MP4, selects external subtitles and responds to Home Assistant. It resumes after a stop and disappears from the session list at sign-out. | Native apps, LAN discovery, remote browsing on a supporting player, queue, messages, casting and a sustained reconnect check. |
| Home Assistant Core 2026.12.3 with jellyfin-apiclient-python 1.21.0 | The built-in integration signs in, discovers Moonfin, follows playback, loads artwork, pauses, seeks, plays and stops it after a reload. Adding another account fails on both servers. | A separate server in the same instance, a server outage, household devices and media browser playback. |
| [Swiftfin 1.7.2](https://github.com/jellyfin/Swiftfin/tree/8fa2e2fd2938cb4377c9b73cc08d61e054f625ef) | Unavailable. Source inspection only. Xcode disabled simulator support because CoreSimulator 1174.21 was older than the required 1215.3. The attempted isolated build produced no runnable app. | All app behavior, including iOS and tvOS 27.2. |
| Infuse | Unavailable. No installed release or disposable app profile. No version or requests observed. | All sync, artwork, collections, playback, seeking, preview, marker and access removal checks. |

## Repeat the run

From the repository root, use the [comparison prerequisites](jellyfin-comparison.md),
Chrome, Caddy 2.11.9 on PATH, curl and uv. The build checks the pinned Jellyfin checkout.
Use a separate process per server because the Python client shares state within a process.

```sh
(
  set -eu
  scratch=$(mktemp -d)
  trap 'rm -rf "$scratch"' EXIT
  curl -fsSL https://github.com/Moonfin-Client/Moonfin-Core/releases/download/3.2.0/moonfin-web-v3.2.0.tar.gz -o "$scratch/moon.tar.gz"
  uv venv --python 3.14.7 "$scratch/env"
  py="$scratch/env/bin/python"
  uv pip install --python "$py" homeassistant==2026.12.3 jellyfin-apiclient-python==1.21.0 playwright==1.66.1
  PYTHONPATH=tools/jellyfin "$py" -c 'from servers import build; build()'
  "$py" tools/jellyfin/clients.py "$scratch/moon.tar.gz"
  "$py" tools/jellyfin/clients.py "$scratch/moon.tar.gz" --jellyfin
)
```

Both runs should end with `COMPLETE`. This includes reproducing the second-account failure.
`FIXTURE` or `INCOMPLETE` stops at the first failed check. Keep the last completed step,
HTTP status or event type and the player effect. Don't share credentials, pairing codes,
addresses, raw logs or browser traces. Run the same commands on the combined JF12 and
JF13 revision before updating the results.

The check verifies the release archive's SHA-256. Caddy serves Moonfin at its packaged
`/Moonfin/Web/` path and forwards other requests and sockets to the disposable server.
Both listeners use loopback. Moonfin's web network scan and browser service workers are
off. Discovery here means that Moonfin finds the server at the page's origin.
The first probe of `/api/v2/system/info` returned 404 on Bosh. Moonfin continued to
`GET /System/Info/Public` (200). An earlier separate-origin attempt stopped at the
server picker. Keep [sign-in closed to other origins](../specs/jellyfin.md#other-origins).

The comparison helpers generate two H.264/AAC movies. Alpha has a 640×960 JPEG poster
and an English SubRip file. The owner has a main profile and Viewer on Bosh. Another
account has no Movies access. The check verifies that its movie list is empty.
Jellyfin uses separate users. No existing server, account, browser profile or media
directory is needed.

## Saved group players

Run the built-in Jellyfin integration separately from the browser check.
From the repository root on macOS or Linux with Rust and uv, run

```sh
(
  set -eu
  scratch=$(mktemp -d)
  trap 'rm -rf "$scratch"' EXIT
  uv venv --python 3.14.7 "$scratch/env"
  py="$scratch/env/bin/python"
  uv pip install --python "$py" homeassistant==2026.12.3 jellyfin-apiclient-python==1.21.0
  BOSH_HA_PYTHON="$py" cargo test -p jellyfin --test it home_assistant::groups -- --include-ignored
)
```

Expect all tests to pass. The fixture starts both Bosh APIs on loopback
with a temporary database, synthetic accounts, a generated poster and
two simulated players. It runs Home Assistant Core with a temporary
configuration, without its frontend or LAN discovery. The integration
signs in with an app password, finds the idle group, starts playback,
loads the poster, pauses, seeks, resumes, queues an episode and stops.
The test checks the new name in the next session response, the same
entity after restarting the server APIs, loss and return of playback
controls as the players reconnect, removal of playback details after a
profile limit changes, and an unavailable entity after deletion.

The same command also tests a browser and a simulated Apple TV together
through the Jellyfin API. The TV answers AirPlay commands in memory.
The checks cover shared controls, loss of household access during a
handoff, another household account stopping just the TV, and cancellation
when the TV can't load or never starts.

The simulated players use the real socket, tickets and playback routes.
They don't decode video. The check doesn't cover physical synchronization,
automations or when the frontend refreshes a cached device name. See
[CLI-33 and CLI-36](../specs/hand-checks.md#clients).

## What the players did

- Moonfin's Quick Connect initiation, poll and exchange succeeded. The check approves
  the pairing through the server API and checks the returned user. On Bosh, Viewer
  is the selected profile. The main profile sees the session but its pause gets 403.
  The other account cannot list it and its pause gets 404. These two requests come
  from the fixture. On Bosh with pairing off, initiation got 401. Moonfin offered
  password sign-in and showed “QuickConnect is disabled” on selecting Quick Connect.
- Moonfin posted capabilities twice (204). It advertised media control without
  `DisplayContent`. A separate same-profile `POST /Sessions/{id}/Viewing` probe
  got 400 on Bosh. Remote browsing is unsupported on this build. The reference
  server's handling of that command is covered by the [socket comparison](jellyfin-comparison.md#sessions-and-remote-control).
- On Bosh, `PlaybackInfo` returned 200, the video stream 206 and the playing, progress
  and stopped reports 204. Moonfin fetched two 320-wide trickplay sheets and asked
  for media segments. A request alone says nothing about a visible skip button.
  The external track returned 200 and Chrome had the sample cue active.
- Home Assistant ran its config flow and services in Core without its frontend. It used
  an app password for Viewer on Bosh and an account password on Jellyfin. The test
  found Alpha as a playable item in Movies and the watching sensor read one. It checks
  a fresh session poll and the actual video because the integration updates
  its state immediately on sending a command. The video paused, sought to 120 seconds,
  advanced again and closed on stop after reloading the integration. Volume went to
  35%, then zero on mute and back to 35% on unmute. These are video element readings.
  The generated track is silent. Moonfin resumed near two minutes on both servers.
  Signing out from Moonfin removed the session from the server's next list.
- The first failure in Home Assistant came when adding the restricted account.
  After stop, a fresh poll still listed Moonfin under the original user.
  The config flow aborted with `already_configured`. Its next poll lost Moonfin.
  A read through the original integration client then returned the second user.
  Reloading the original entry restored its user and Moonfin. Both servers reproduced this.
  The integration uses the [display preferences ID](../specs/jellyfin.md#home-assistant)
  as its unique ID. Its client library shares the default client, and the second
  login updates that client before the duplicate check. Keep these observations
  with [#486](https://github.com/sibartlett/bosh/issues/486). Changing Bosh's ID
  alone would leave the shared client in place.

## Inputs for JF15 and JF17

We repeated both released-client runs with the JF15 sizing fix on the same platform.
Both reached `COMPLETE`, including playback, remote commands and sign-out. The
second-account issue above reproduced on both servers. These are the decoded sizes
and response body lengths for the same 640×960 JPEG at `/Items/{id}/Images/Primary`.

| Actual poster request | Bosh before JF15 | Bosh with JF15 | Jellyfin |
| --- | --- | --- | --- |
| Moonfin `maxHeight=280&quality=90` | 240×360, 21,566 bytes | 187×280, 15,857 bytes | 187×280, 8,920 bytes |
| Moonfin `maxWidth=480&maxHeight=280&quality=90` | 240×360, 21,566 bytes | 187×280, 15,857 bytes | 187×280, 8,920 bytes |
| Home Assistant `MaxWidth=500&format=jpg` | 600×900, 76,039 bytes | 500×750, 59,599 bytes | 500×750, 75,147 bytes |

Both clients loaded the poster before and after. The fix cuts the response by
5,709 bytes per Moonfin request and 16,440 for Home Assistant on this fixture.
Matching dimensions can still give different byte counts with different encoders.
The runs don't establish visual quality. Browser interception disables the HTTP
cache, so [separate requests](jellyfin-comparison.md#picture-bounds-and-caching)
check revalidation, replacement and loss of access.

On both servers Moonfin asked for `/Items` with limits of 30, 40 and 100 and no
`StartIndex` in the observed requests. Home Assistant browses the movie folder via
`/Users/{id}/Items` with `parentId` and `fields=childCount` in the integration source.
Two films never required a second page. The AAC language tag is `und` (undetermined).
Playback worked, but this run didn't exercise an audio-language filter or playlist rename. Keep the
[paired list cases](jellyfin-comparison.md#libraries-and-lists) for those differences.
In Swiftfin's release source, [ItemLibrary](https://github.com/jellyfin/Swiftfin/blob/8fa2e2fd2938cb4377c9b73cc08d61e054f625ef/Shared/Objects/Libraries/ItemLibrary.swift#L300-L308)
sends a page size and offset, and [UserViewLibrary](https://github.com/jellyfin/Swiftfin/blob/8fa2e2fd2938cb4377c9b73cc08d61e054f625ef/Shared/Objects/Libraries/UserViewLibrary.swift#L348)
asks for a primary image with maximum width 500. Its [command handler](https://github.com/jellyfin/Swiftfin/blob/8fa2e2fd2938cb4377c9b73cc08d61e054f625ef/Shared/Services/UserSession/UserSessionManager%2BSocketCommands.swift#L71-L75)
maps PlayNext and PlayLast to next and previous track. Verify the effect on a device.

The owner still runs [CLI-31 to CLI-33](../specs/hand-checks.md#clients). Keep
[Live TV and recording](https://github.com/sibartlett/bosh/issues/487) separate.
No Swiftfin or Infuse result is inferred from the crate tests.

## Movie pages and the audio filter

For JF17 we repeated the Moonfin Web 3.2.0 check on the same platform, with
Bosh based on `56c350109` and the pinned Jellyfin 12.4. Use the same archive,
Caddy and Quick Connect setup above. In a disposable Movies folder add 123
numbered MP4s, Page Film 001 through 123 (2025). Remux Alpha with FFmpeg
`-c copy -t N -metadata:s:a:0 language=eng`, using durations 131 through 253
seconds. Identical copies of Alpha in an earlier setup left Bosh with only
two titles. Rescan, check that Movies has 125 titles and the restricted
account sees none, then open Movies and scroll to the end.

Moonfin asked for `/Items` sorted by `SortName`. On each server all three
requests returned 200 and total 125. Each response echoed its requested start.
The three pages held 125 distinct IDs and Moonfin showed Page Film 123.

| StartIndex | Limit | Count | First and last |
| ---: | ---: | ---: | --- |
| 0 | 75 | 75 | Audit Alpha to Page Film 073 |
| 75 | 48 | 48 | Page Film 074 to 121 |
| 123 | 48 | 2 | Page Film 122 to 123 |

In a separate control on Bosh we changed only the second response's
`StartIndex` from 75 to zero in the browser. Moonfin still requested 123
next and displayed the last movie. This build didn't depend on that echo
to advance. No such conclusion is possible for artist pages or other apps.

For a shorter run keep just the first five added films alongside Alpha
and Beta. Once all seven are probed, open Movies, then Sort & Filter,
Audio Language and Undetermined (und). On both servers Moonfin requested
`/Items/Filters2` with `IncludeItemTypes=Movie` and the library ID. It sent
`AudioLanguages=und` with the same parent, `StartIndex=0` and `Limit=75`.
The response and the grid both went from seven titles to just Alpha and Beta.
See the [paired controls](jellyfin-comparison.md#movie-pages-and-audio-languages)
for library restrictions. No artist page or negative offset was requested.
