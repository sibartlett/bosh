---
title: Set up live TV
description: Connect a tuner or TV subscription so your household can watch and record programs.
sidebar:
  order: 7
---

## Add a provider

Sign in as an administrator and open **Settings → Live TV → Providers**.
Choose **Add a provider**. Follow the guide for your source to test it
and bring in the channels you want.

- **HDHomeRun** — [Scan for channels and connect your tuner](/docs/integrations/hdhomerun/).
  You can watch even if the tuner has no program listings.
- **M3U playlist** or **Xtream** — [Set up IPTV with a playlist or
  your provider’s sign-in details](/docs/integrations/iptv/).

## Fill in the program guide

Open **Live TV → Guide**. If the listings are correct and go far enough
ahead for your recordings, skip this step.

Otherwise, ask your TV provider or guide service for an XMLTV file
or a link to one. The file lists programs and times for each channel.
Choose a guide that covers your local stations.

1. In **Settings → Live TV → Guides**, choose **Add a guide → XMLTV**.
2. Choose **By address** and paste the guide URL, or choose **A file on
   the server** and enter the full path. With Docker, use a file Bosh
   can read inside the container. For example, if you mounted `/srv/media`
   as `/media`, enter `/media/guide.xml` for `/srv/media/guide.xml`.
   Choose **Add**.
3. Once the schedule loads, check **Live TV → Guide**. Bosh tries to
   match channels automatically. Check the program and start time.
   For a longer schedule, look for a program beyond the old end time.

### Match a channel to XMLTV

Only match a channel by hand if its listings are still missing, wrong
or too short.

1. Use the station ID your provider gave you only if it’s for the
   guide you want to use. If you’re replacing a short schedule, look
   up the ID in the new guide.

   To find the ID, open the XMLTV file in a text editor. If you added
   it by address, download a copy first. Unpack it if it ends in `.gz`.
   Search for the station’s name in a `<display-name>` entry.
   Copy the ID from the `<channel>` tag just above it. If the tag says
   `<channel id="bbc1.uk">`, copy `bbc1.uk`.
2. In **Settings → Live TV → Channels**, choose **All** and search by
   name or number. To see only channels without a guide, choose **No guide**.
3. Choose **Edit** for the channel. Under **Guide**, select the guide
   the ID came from. Enter the ID in **Guide channel** and choose **Save**.
4. Check the station and program times in **Live TV → Guide**. If you
   switched guides for a longer schedule, look beyond the old end time.

If a whole channel is missing, check which groups you brought in and
whether the channel is hidden.

## Prepare for recordings

Under **Settings → Live TV → Providers**, find **Watching and recording**.
Leave **Recordings folder** empty to use the server’s data folder or
enter a folder Bosh can write to and choose **Save**. Check free space
on that drive. The default Docker media folder is read-only.

If your provider allows one stream, a recording may need the connection
you’d use to watch a different channel. For IPTV, [check the limit and
resolve recording conflicts](/docs/integrations/iptv/#resolve-a-recording-conflict).

## Let someone watch

1. In **Settings → Users**, open the account and choose a profile.
2. Under **Can do → Live TV**, turn on **Watch Live TV** to show the
   channel groups and recording settings.
3. Choose **Every group** or use **Only these** to select specific
   groups. Turn on **Record programs** if the person should be able
   to record.

If an option is unavailable, check the account’s main profile first.
Other profiles can only use the groups and permissions it allows.

For profiles that can record, [check which libraries they can use](/docs/managing-your-household/viewing-limits/#open-a-profiles-limits).
They need a shows library for episodes or a movies library for movies.
See [Watch and record live TV](/docs/using-bosh/live-tv/) for the viewing
and recording steps.
