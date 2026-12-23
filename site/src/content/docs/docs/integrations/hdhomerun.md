---
title: Set up HDHomeRun
description: Watch a channel from your tuner first, then decide whether you need a longer program guide.
sidebar:
  order: 6
---

## Find channels on the tuner

You’ll need an administrator account on a [development build of Bosh](/docs/getting-started/install-bosh/)
and an HDHomeRun on the server’s network. You can watch live TV
without a program guide.

1. [Connect the HDHomeRun](https://info.hdhomerun.com/info/getting_started)
   to your antenna or cable feed, your router and power.
2. On the same network, open `http://hdhomerun.local`. If you have
   several tuners, use the device ID on the one you want, for example
   `http://104fffff.local`. You can also find its address on your router.
3. Open **Channel Lineup** and choose **Detect Channels**. Wait for
   the scan to finish. Bosh skips channels marked as protected by DRM
   (digital rights management). Pick a channel you recognize and note
   its number and station name. Use its number in place of 7.1
   throughout this guide.
4. Play that channel in the HDHomeRun app. If it’s missing or breaks
   up, check the feed and scan again before adding the tuner to Bosh.

## Add the tuner to Bosh

1. Open **Settings → Live TV → Providers → Add a provider** and
   choose **HDHomeRun**.
2. Pick the tuner by its device ID. If it’s missing, enter its local
   address, such as `192.168.1.52`, under **Not listed? Enter its address**.
   A name such as `hdhomerun.local` works too, if the computer running Bosh
   can find the tuner by it. In Docker, use the IP address.

   Docker and separate networks can keep Bosh’s discovery request from
   reaching the tuner. The server still needs to reach the tuner directly.
3. Choose **Test**. Check the channel count and connection limit.
   If it doesn’t answer, open the tuner’s address from the server.
   Check that both are on the same network and reserve the tuner’s
   address on your router before testing again.
4. Choose **Add the tuner**. If you see **Next: choose what to bring in**
   instead, choose it and select the groups you want. Allow a minute
   or two for the channels to appear.

## Check playback and the guide

1. On a [profile with Live TV access](/docs/managing-your-server/live-tv/#let-someone-watch),
   open **Live TV → Channels**. Play 7.1 and check the picture and sound.
   You can tune in even when there’s no program listed.
2. Open **Live TV → Guide**. The tuner’s own guide may show a few hours
   of programs. If you only want to watch live, you can stop here.

If the guide is empty or stops too soon, you can
[add an XMLTV guide](/docs/managing-your-server/live-tv/#fill-in-the-program-guide).
Before you [test a recording](#test-a-recording), check that the
current program on 7.1 matches what’s playing and that the guide
shows the program you want to record.

## Find missing programs

- **The channel is missing.** Check the tuner’s scan first. In
  **Settings → Live TV → Providers**, check **Refreshed** for your
  tuner. If you scanned after the last refresh, wait for Bosh to read
  the lineup again. It does this every 24 hours by default. **Fetch now**
  under **Guides** updates program listings only.
- **The channel is still missing after a refresh.** Check **Hidden**
  in **Settings → Live TV → Channels**. If only one viewer is missing
  the channel, [check their profile](/docs/managing-your-server/live-tv/#let-someone-watch).
- **One channel has no listings or shows the wrong station.**
  [Check which guide the channel uses](#change-a-channels-guide).
- **Several schedules stop early.** In **Settings → Live TV → Guides**,
  check **Days kept ahead** and when Bosh last fetched the guide.
  Choose **Fetch now**. Bosh can only show programs the source lists.
  You can still watch when the listings run out.

### Change a channel’s guide

1. In **Settings → Live TV → Channels**, choose **All**, find the
   channel and choose **Edit**.
2. To undo a manual choice, set **Guide** to **As the lineup has it**.
   Bosh can then use the tuner’s guide or find a match automatically.
   To use XMLTV instead, select your XMLTV guide and enter the
   [channel ID from the file](/docs/managing-your-server/live-tv/#match-a-channel-to-xmltv)
   in **Guide channel**.
3. Choose **Save**. In **Live TV → Guide**, check the station and
   the start time of the next program.

## Test a recording

1. [Check the recordings folder](/docs/managing-your-server/live-tv/#prepare-for-recordings)
   and [turn on **Record programs** for your test profile](/docs/managing-your-server/live-tv/#let-someone-watch).
   Stop other streams so a tuner is free.
2. In **Live TV → Guide**, open a short upcoming program on 7.1.
   Choose [Record or Record this movie](/docs/using-bosh/live-tv/#record-a-program-or-series).
3. Under **Recordings → Coming up**, look for **Scheduled**.
   If it will be missed, check for overlapping recordings and how
   many connections are reserved for watching. In **Settings → Live TV
   → Providers**, choose **Edit** and check **Kept for this home**.
   Those connections can’t record.
4. After it ends, open **Recordings → Recorded**. Play the recording
   and check that you got the program you expected, with sound.
