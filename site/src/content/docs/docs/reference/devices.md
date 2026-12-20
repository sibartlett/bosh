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
- **Google Cast and AirPlay** — Only profiles on the server owner’s
  account can cast. Choose the receiver in **Casting and
  remote control**. The server needs direct access to the receiver.
  [Check the casting requirements](/docs/using-bosh/watch-on-tv/#cast-a-movie)
  if the TV doesn’t appear.

## Jellyfin apps

Choose Bosh from the list of servers in a Jellyfin app. If it doesn’t
appear, [enter the server address yourself](/docs/troubleshooting/connections/#a-jellyfin-app-cant-find-bosh).
Features vary by app.

If the app offers **Quick Connect**, you can sign in without typing
your password there. Use it, or an app password, if your account has
two-step sign-in or the server has password sign-in turned off. Your
regular password won’t work in the app in either case.

1. Choose **Quick Connect** in the app. Keep the six-digit code on screen.
2. In Bosh, open **Account → Quick Connect**, enter the code and choose
   **Continue**. Only use a code you can see on your own device.
3. Check the app and device names. Choose the profile you want to use
   and select **Approve as** for that profile.

If the app only accepts a name and password, use **Account → Apps and
devices → New app password** from your main profile. Name the app,
choose **Make the password** and enter the sign-in name and password
Bosh shows you. You’ll only see that password once.

## Check a video in your browser

Bosh asks the browser which formats it can play. It checks for H.264,
HEVC, VP9 and AV1 video. For audio it checks for AAC, MP3, Opus, Vorbis,
FLAC, AC-3 and E-AC-3. The answers depend on the browser and device.

Stream a movie you know, choose the audio and subtitles you normally use
and open **Settings → How it plays** in the player. Compare the [playback
method](/docs/reference/media-formats/#how-a-file-plays) on each device.
If the original video won’t play, the server may be able to convert it.
