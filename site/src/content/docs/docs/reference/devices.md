---
title: Device compatibility
description: Choose how to watch, cast or keep downloads on your phone, computer or TV.
sidebar:
  order: 3
---

## Offline viewing

Open your server’s address in a browser to stream. For downloads, use
an [HTTPS address](/docs/managing-your-server/https/) even at home.
Your [profile also needs permission](/docs/managing-your-household/download-permissions/)
to download to that device.

| Device | Where to watch offline |
| --- | --- |
| iPhone or iPad | [Install the web app](/docs/using-bosh/install-the-web-app/) and open it from the Home Screen. |
| Android, Windows, Linux or macOS | Use a browser that supports offline storage or the installed web app. |
| TV browser | Stream while connected. A TV browser can’t keep downloads. |

A browser needs private file storage and the ability to open Bosh
offline. To check yours, open **Downloads** on the device. If it can
only send downloads elsewhere, follow the instructions there or try
another browser.

Before you travel, [play a download with the network disconnected](/docs/using-bosh/watch-offline/#find-your-downloads).
Use the same browser or installed app that downloaded it.

## TVs and casting

- **TV browser** — Open the server address on the TV. Use **TV mode**
  for remote control navigation, or [control that browser from your phone](/docs/using-bosh/watch-on-tv/#use-your-phone-as-a-remote).
- **Synchronized playback** — [Play on several devices in sync](/docs/using-bosh/watch-on-tv/#play-on-several-devices-in-sync)
  with browsers that can seek and adjust playback speed. Check **Select
  multiple** in the casting menu to see which players can join.
- **Google Cast and AirPlay** — Profiles on the server owner’s account
  and on accounts marked **Lives here** can cast. Choose the receiver in **Casting and
  remote control**. The server needs direct access to the receiver.
  [Check the casting requirements](/docs/using-bosh/watch-on-tv/#cast-a-movie)
  if the TV doesn’t appear.

## Jellyfin apps

[Watch with Jellyfin apps](/docs/integrations/jellyfin/) to find your
server, sign in with Quick Connect or an app password and check that a
movie resumes on both devices. Each Bosh profile has its own progress.
[What works in each app](/docs/integrations/jellyfin/#what-works-in-each-app)
depends on the player and version.

## Check a video in your browser

Bosh asks the browser which formats it can play. It checks for H.264,
HEVC, VP9 and AV1 video. For audio it checks for AAC, MP3, Opus, Vorbis,
FLAC, AC-3 and E-AC-3. The answers depend on the browser and device.

Stream a movie you know, choose the audio and subtitles you normally use
and open **Settings → How it plays** in the player. Compare the [playback
method](/docs/reference/media-formats/#how-a-file-plays) on each device.
If the original video won’t play, the server may be able to convert it.
