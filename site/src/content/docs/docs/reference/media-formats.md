---
title: Media formats
description: Check which video and subtitle files Bosh finds and how it plays them on your device.
sidebar:
  order: 2
---

## Video files

Bosh looks for these filename extensions in movie and TV libraries.

- `.mkv`, `.mp4`, `.m4v`, `.mov`, `.webm`
- `.ts`, `.m2ts`, `.mts`, `.mpg`, `.mpeg`
- `.avi`, `.wmv`, `.asf`, `.flv`, `.f4v`, `.ogv`, `.3gp`, `.divx`, `.rmvb`

The extension tells Bosh which files to inspect. Bosh then uses FFprobe
to read the video, sound and subtitle tracks. Changing a filename from
`.mkv` to `.mp4` won’t convert the video.

If a title never appears, [check the folder and the scan results](/docs/troubleshooting/missing-media/).

## Subtitle files

Keep a separate subtitle file beside the video and use the same base
name. For example, `Dune (2021).en.srt` adds an English track to
`Dune (2021).mkv`.

| Format | Extension |
| --- | --- |
| SubRip | `.srt` |
| WebVTT | `.vtt` |
| Advanced SubStation Alpha or SubStation Alpha | `.ass`, `.ssa` |
| PGS picture subtitles | `.sup` |

You can add language and track labels to the filename. For example,
`Dune (2021).en.forced.srt` might contain translations for just the
scenes in another language. Use `.sdh` for a track that includes
sound cues and speaker names.

If a player can’t show picture subtitles, Bosh may need to draw them
into the video. This requires video conversion. An administrator can
choose how to handle them in **Settings → Playback → Subtitles**.

## How a file plays

A file’s container holds the tracks. The codecs describe how the video
and audio are encoded. Two MP4 files can play differently if one uses
H.264 video and the other uses HEVC.

While streaming, open **Settings → How it plays** in the player
to see which tracks changed. [Compare playback examples](/docs/reference/playback-and-transcoding/)
to see why Bosh might convert just the sound.

- **Direct Play** sends the original file to the player.
- **Direct Stream** repackages the tracks for streaming. Bosh can keep
  the original video even when it needs to convert the audio.
- **Transcoding** converts a track. For example, choosing a lower
  resolution makes the server convert the video.

The same movie can play directly on one device and need conversion
on another. [Check your device](/docs/reference/devices/) or
[troubleshoot playback](/docs/troubleshooting/playback/) if it won’t start.
