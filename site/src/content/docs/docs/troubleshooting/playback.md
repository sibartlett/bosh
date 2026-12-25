---
title: Fix playback problems
description: Find out why a movie won’t start, keeps buffering or plays without sound.
sidebar:
  order: 1
---

## Find out what’s affected

Try another movie on the same device. Then try the original movie on
another device, if you have one.

- **One title fails everywhere.** If Bosh says it’s unavailable, ask the
  server administrator to [check the media folder](/docs/troubleshooting/missing-media/#check-the-folder).
- **One device has trouble.** Open the title and select the line showing
  the picture quality and audio. If you see **Copy**, try a different
  version. The [formats a device can play](/docs/reference/media-formats/)
  vary by browser.
- **Nothing plays.** If you can’t open your library either,
  [check the connection](/docs/troubleshooting/connections/). If you see
  **Too many streams**, stop playback on a device you’re no longer using
  and try again. If you see **This can’t play in this browser**, the player
  says why. When it names Media Source Extensions, turn them on in the
  browser’s settings, or use another browser.

## The picture keeps buffering

1. While streaming, open **Settings → Quality** in the player and try a
   lower resolution if one is available. If that helps, keep it for now.
   Choose **Automatic** to let Bosh adjust the quality again.
2. If the picture still pauses, open **Settings → How it plays**.
   Check **Right now** during playback. If **Loaded** keeps showing
   **Waiting for data**, the player is running out of video. Try the
   same scene on a stronger connection.
3. If you see **Dropped frames** and the number keeps climbing while
   several seconds are loaded, try another device. The player may be
   struggling to display the video in time.

## The sound or subtitles are missing

Check the volume on the device playing the movie, especially if you’re
casting. Open **Audio and subtitles** and try another soundtrack or a text
subtitle track. If you’re watching a download, only the tracks you
downloaded are available. When connected, choose **Settings → Stream
instead** in the player to try the other tracks.

If the words don’t match the sound, [adjust subtitle timing](/docs/using-bosh/playback/#change-the-audio-or-subtitles).

## Check the server

If you manage Bosh, open **Settings → Playback**. Check that the
**Transcoder** is running. When a browser can’t play the original video,
**Video conversion** needs to be on. Check **Activity** for other
streams if the server has reached a limit.

For repeated stalls, [compare the player with Activity](/docs/reference/playback-and-transcoding/#track-down-buffering).
If several conversions slow the server down, [check hardware acceleration](/docs/managing-your-server/hardware-acceleration/).
If you can repeat the problem, [collect playback details](/docs/troubleshooting/logs/)
before restarting the server.
