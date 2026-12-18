---
title: Check playback details and logs
description: Collect the details a server administrator needs to investigate a problem.
sidebar:
  order: 4
---

## While the movie is playing

While streaming, open **Settings → How it plays** in the player. This
panel isn’t available for a download. Note the title, how far into the
movie you are and the time of day. If the problem happens at the same
scene every time, include that detail.

- **Why** explains what Bosh had to change for this device.
- **What goes in and comes out** compares the original video, audio
  and subtitles with what the player receives.
- **Right now** shows how much video is loaded and how many frames
  the player dropped, if your browser reports them.

If playback never starts, note the exact message instead. Tell your
administrator which device and browser you used and whether you were
at home or away.

## Find the relevant lines

Open **Settings → Logs** as an administrator and confirm your identity
if prompted. Look for the error soon after it happens, before newer
messages replace it.

1. Choose **Server** for sign-in, scanning or playback decisions.
   Choose **Transcoder** for reading media files and converting video.
2. Set **Time** to the period when the problem happened. Start with
   **Warnings and errors** under **Level**. Use **Area** to narrow
   the results, for example to **Scan** in the server log.
3. Open a line to see its details. If it has a request id, choose
   **All this request’s lines** to follow the same request through
   both logs. You can also paste a request id into **Find**.

If nothing matches, widen the time range and set **Level** to
**Everything** to include messages below the usual cutoff.

## Record more detail

1. Choose **Log more detail**. Select the area you’re investigating
   and choose **Debug**.
2. Confirm with **Log more until** and repeat the steps that caused
   the problem. Set **Level** to **Everything** to see the new lines.
3. Use the button beside the notice to switch back when you’re done.
   Bosh also returns to the previous level after an hour or a restart.

## When Bosh won’t open

Check the terminal where you started Bosh, run `docker compose logs bosh`
from the Docker Compose folder or open the Bosh log in Synology’s
**Package Center**. In the [data folder](/docs/reference/configuration/#data-folder),
look for `logs/bosh.log` and `logs/transcoder.log`.

## Share an excerpt

Use **Copy this line** or copy just the lines around the error. Read
them before sharing. Remove names, addresses, file paths, setup links,
tokens and other private details. Include what you tried and what you
expected to happen.
