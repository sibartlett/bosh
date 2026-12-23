---
title: Set up IPTV with M3U and Xtream
description: Bring your TV subscription into Bosh, match a channel to its schedule and record a program.
sidebar:
  order: 6.5
---

## Choose how to connect

You’ll need an administrator account on a [development build of Bosh](/docs/getting-started/install-bosh/)
and the details from your internet TV provider. Ask how many streams
your subscription allows at once. Keep playlist files, addresses and
guide links private. They can contain your password.

Open **Settings → Live TV → Providers → Add a provider**. If your
provider offers both formats, choose one for this subscription.
Xtream can tell Bosh the connection limit and supply program listings.

### M3U playlist

1. Choose **M3U playlist**. Under **The playlist**, choose where
   Bosh should read the channel list.
   - **By address** — Paste the full **Playlist address**, including
     anything after the question mark. Use the provider’s HTTPS link
     if available.
   - **A file on the server** — Enter the full path to a readable file.
     For example, if Docker mounts `/srv/iptv` at `/tv`, enter
     `/tv/channels.m3u`. Bosh reads it again at each refresh, so
     keep the file up to date at that path.
2. Set **Connections at once** to your subscription’s limit.
   Then [test the lineup](#test-the-lineup).

### Xtream

1. Choose **Xtream**. Under **Server address**, enter the provider’s
   address with its port, for example `https://tv.example.com:8443`.
2. Enter the **User name** and **Password** the provider gave you for
   Xtream. These may differ from the ones for its billing website.

## Test the lineup

1. Choose **Test**. Check the channel count. For Xtream, check the
   subscription status and connection limit if shown. If the test
   fails, check that the server can read the file or reach the address.
   For a refused login, check the Xtream credentials with your provider.
2. Choose **Add**. If you see **Next: choose what to bring in** instead,
   choose it. Bosh asks if the list exceeds 2,000 channels or
   100 groups. Use **Find a region or group** to pick a few groups you
   watch. Review the selection, then choose **Bring in** with the
   channel count. If the list loads after you leave this screen,
   return to **Providers → Choose what to bring in**.
3. Allow a minute or two for the list to load. On a
   [profile with Live TV access](/docs/managing-your-server/live-tv/#let-someone-watch),
   open **Live TV → Channels**. Play a familiar station. Check the
   picture and sound.

If a channel is missing, check **Settings → Live TV → Groups**.
Bosh keeps the groups you left out. New groups in a large lineup
start hidden too. To change a large lineup, select **Choose groups**
under **Providers**. If only one viewer is missing a group,
check which groups their profile can watch.

## Match the program guide

Open **Live TV → Guide** and find the station you played. Check the
current program and the start time of the next one. Xtream has its
own guide, and an M3U playlist can include a link to XMLTV listings.
You can watch without listings, but you need them to schedule a program.

- **No schedule or too few days?** In **Settings → Live TV → Guides**,
  check **Days kept ahead**. Bosh keeps 7 days by default and up to
  14 days. Increase the setting if needed, then choose **Fetch now**
  for your guide. The web guide’s date picker still covers today and
  the next 6 days. If your provider has no listings for those dates,
  [add an XMLTV file or address](/docs/managing-your-server/live-tv/#fill-in-the-program-guide).
- **Wrong station or one empty row?** Bosh uses the M3U channel’s
  `tvg-id` or the Xtream guide ID to find listings. If your provider
  supplies the guide automatically, ask for the station’s ID in that
  guide. With the ID or an XMLTV file, [match the channel by hand](/docs/managing-your-server/live-tv/#match-a-channel-to-xmltv).
  If you can’t get either, [add another guide](/docs/managing-your-server/live-tv/#fill-in-the-program-guide).
  Check the station and times again before recording.

## Test a recording

Your test profile needs access to a shows library for episodes or
a movies library for movies. If you don’t see **Record**, check
[the library and who can use it](/docs/managing-your-server/libraries/#add-a-folder-or-a-library).

1. [Check the recordings folder](/docs/managing-your-server/live-tv/#prepare-for-recordings)
   and give your test profile [permission to record](/docs/managing-your-server/live-tv/#let-someone-watch).
2. In **Live TV → Guide**, open a short upcoming program on that station.
   [Record one airing](/docs/using-bosh/live-tv/#record-a-program-or-series)
   and look for **Scheduled** in **Recordings → Coming up**.
3. After the program ends, open **Recordings → Recorded**. Play it
   and check the program, picture and sound.

### Resolve a recording conflict

If a program will be missed, open the conflict in **Coming up**.
With one connection, you can only record one channel at a time.
Even back-to-back programs on different channels can overlap if a
recording starts early or ends late.

If the limit looks wrong, confirm it with your provider. Open
**Settings → Live TV → Providers** and choose **Edit** for that provider.

- **M3U** — Set **Connections at once** to the confirmed limit.
- **Xtream** — If the provider doesn’t report a limit, Bosh assumes
  one connection. To enter the confirmed limit yourself, clear
  **Use the account’s limit** and set **Connections at once**.

After changing the limit, choose **Save**. Allow about five minutes
for Bosh to update the schedule, then check **Recordings → Coming up**
again. Look for **Scheduled** beside the recording you want.

If the programs still conflict, choose **Change the rule** to check
**Start early** and **End late**. If you need both programs in full,
look for another airing. Otherwise, choose **Skip this one** for a
competing series episode and check the schedule again.
