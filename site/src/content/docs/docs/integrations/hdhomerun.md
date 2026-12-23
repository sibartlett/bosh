---
title: Set up HDHomeRun and Schedules Direct
description: Watch a channel from your tuner first, then decide whether you need a longer program guide.
sidebar:
  order: 6
---

## Find channels on the tuner

You’ll need an administrator account on a [development build of Bosh](/docs/getting-started/install-bosh/)
and an HDHomeRun on the server’s network. You can watch without a
Schedules Direct subscription.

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
   Docker and separate networks can keep Bosh’s discovery request from
   reaching the tuner. The server still needs to reach the tuner directly.
3. Choose **Test**. Check the channel count and connection limit.
   If it doesn’t answer, open the tuner’s address from the server.
   Check that both are on the same network and reserve the tuner’s
   address on your router before testing again.
4. Choose **Add the tuner**. If Bosh asks
   [what to bring in](/docs/managing-your-server/live-tv/#add-a-provider),
   finish that step. Allow a minute or two for the channels to appear.

## Watch without a subscription

1. On a [profile with Live TV access](/docs/managing-your-server/live-tv/#let-someone-watch),
   open **Live TV → Channels**. Play 7.1 and check the picture and sound.
   You can tune in even when there’s no program listed.
2. Open **Live TV → Guide**. The tuner’s own guide may show a few hours
   of programs. If it covers what you want, [try recording](#test-a-recording)
   or stop here.

A guide tells you when programs air. To schedule further ahead,
you can [use an XMLTV file](/docs/managing-your-server/live-tv/#fill-in-the-program-guide)
or check whether you can use Schedules Direct.

## Add a Schedules Direct lineup

:::caution[Check before you subscribe]
Schedules Direct is a paid service. Bosh isn’t currently on its
[approved software list](https://www.schedulesdirect.org/approvedsoftware).
Skip the Schedules Direct steps unless you have its approval to use Bosh.
Check the [subscription agreement](https://schedulesdirect.org/sagreement)
before sharing guide data or making your server available online.
:::

A lineup lists the stations for an area and type of reception. Adding
or removing one here changes your Schedules Direct account for every
app that uses it.

1. In **Settings → Live TV → Guides**, choose **Add a guide →
   Schedules Direct**. Enter your Schedules Direct user name and password
   and choose **Sign in**. If it’s already connected, choose **Lineups**
   on its guide.
2. Check **Your account’s lineups**. If yours is there, skip to
   **Next: match stations**. Check the account limit before removing
   anything. The service limits how many changes you can make each day.
3. Under **Add a lineup**, choose **Country**, enter the tuner’s
   **Postal code** if asked and choose **Find lineups**.
4. Choose **Add** beside the matching service and area. For an antenna,
   choose the local over-the-air lineup. Check that it appears on your
   account, then choose **Next: match stations**.

## Match stations

If a row says **Another guide’s**, the channel already uses a guide
such as XMLTV. Saving here keeps that guide. To switch the channel to
Schedules Direct, [change its guide in Channels](#change-a-channels-guide).

1. Compare the tuner’s channels with the **Schedules Direct station**
   column. Bosh tries the channel number first, then the station’s
   call sign. Check the station you watched earlier. If Bosh picked
   the wrong station, check the area and service under **Lineups**
   before saving.
2. You can choose a station only for rows marked **To match**. Look
   for its call sign and number. If you’re unsure, choose **Leave
   without a guide**.
3. Wait for Bosh to read the stations, then choose **Save and fetch
   the guide**. Allow a minute or two for listings to arrive.
4. In **Live TV → Guide**, compare the current program on 7.1 with
   what’s playing. Check the start time of the next program too.

## Find missing programs

- **The channel is missing.** Check the tuner’s scan first. In
  **Settings → Live TV → Channels**, check **Hidden**. If only one
  viewer is missing the channel, [check their profile](/docs/managing-your-server/live-tv/#let-someone-watch).
- **One channel has no guide.** In **Channels**, filter by **No guide**.
  Return to **Guides → Schedules Direct → Match stations** to match it.
  If the station is missing, check the area and service under **Lineups**.
- **The listings are for another station.** [Change the channel’s guide](#change-a-channels-guide)
  to correct the match.
- **Several schedules stop early.** In **Guides**, check **Days kept
  ahead** and the last fetch. If the account has lapsed, renew with
  Schedules Direct first. Choose **Fetch now** and check the guide again.
  Channels still play when stored listings run out, but Bosh needs
  listings to find future airings.

### Change a channel’s guide

1. In **Settings → Live TV → Channels**, choose **All**, find the
   channel and choose **Edit**.
2. If you know the Schedules Direct station ID, choose **Schedules
   Direct** under **Guide** and enter the ID in **Guide channel**.
   Otherwise, choose **As the lineup has it** under **Guide** to clear
   a manual choice. Choose **Save**.
3. Check the listings in **Live TV → Guide**. If you still need to
   match the station, check the area and service under **Settings →
   Live TV → Guides → Schedules Direct → Lineups**, then return to
   [Match stations](#match-stations).

Bosh may still match the channel to XMLTV automatically. If you see
**Another guide’s** again, keep that guide until you have the Schedules
Direct station ID. If Bosh suggests the wrong station, skip saving.
You can [use XMLTV](/docs/managing-your-server/live-tv/#fill-in-the-program-guide)
for just that channel.

## Test a recording

1. [Check the recordings folder](/docs/managing-your-server/live-tv/#prepare-for-recordings)
   and give your test profile **Record programs**. Stop other streams
   so a tuner is free.
2. In **Live TV → Guide**, open a short upcoming program on 7.1.
   Choose [Record or Record this movie](/docs/using-bosh/live-tv/#record-a-program-or-series).
3. Under **Recordings → Coming up**, look for **Scheduled**.
   If it will be missed, check for overlapping recordings and how
   many connections are reserved for watching. In **Settings → Live TV
   → Providers**, choose **Edit** and check **Kept for this home**.
   Those connections can’t record.
4. After it ends, open **Recordings → Recorded**. Play the recording
   and check that you got the program you expected, with sound.
