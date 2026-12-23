---
title: Set up live TV
description: Connect a tuner or TV subscription so your household can watch and record programs.
sidebar:
  order: 7
---

## Add a provider

Sign in as an administrator and open **Settings → Live TV → Providers**.
Choose **Add a provider** and select the kind you have.

- **HDHomeRun** — [Scan for channels and connect your tuner](/docs/integrations/hdhomerun/).
  You can watch without a guide subscription.
- **Xtream** — Enter the server address, user name and password from
  your TV provider.
- **M3U playlist** — Enter the playlist address or choose **A file on
  the server** and enter its full path. With Docker, use the path inside
  the container. Set **Connections at once** to your provider’s limit.
  Keep playlist addresses private because they can include your password.

Choose **Test**. When the provider answers, add it. For a large lineup,
Bosh asks which groups to bring in first. Start with a region you watch.
You can change the selection later under **Providers**.

## Fill in the program guide

Open **Live TV → Guide**. If the listings are correct and go far enough
ahead for your recordings, skip this step.

If you have an HDHomeRun, [check whether you can use Schedules Direct to match stations](/docs/integrations/hdhomerun/#add-a-schedules-direct-lineup).

For any provider, use these steps to add an XMLTV guide or replace
a short schedule.

1. In **Settings → Live TV → Guides**, choose **Add a guide → XMLTV**.
2. Choose **By address** and paste the guide URL, or choose **A file on
   the server** and enter the full path. With Docker, use a file Bosh
   can read inside the container. For example, if you mounted `/srv/media`
   as `/media`, enter `/media/guide.xml` for `/srv/media/guide.xml`.
   Choose **Add**.
3. Once the schedule loads, open **Channels**. Choose **All** and
   search by name or number. To see only channels without a guide,
   choose **No guide**.
4. Choose **Edit** for the channel. Under **Guide**, select the XMLTV
   guide. In **Guide channel**, enter the channel ID from the file.
   If the file says `<channel id="bbc1.uk">`, enter `bbc1.uk`. Choose **Save**.
5. In **Live TV → Guide**, check the program and start time. If you
   replaced a short schedule, look for a program beyond its old end time.

If a whole channel is missing, check which groups you brought in and
whether the channel is hidden.

## Prepare for recordings

Under **Settings → Live TV → Providers**, find **Watching and recording**.
Leave **Recordings folder** empty to use the server’s data folder or
enter a folder Bosh can write to and choose **Save**. Check free space
on that drive. The default Docker media folder is read-only.

Check the provider’s connection limit. If it allows one stream, a
recording may need the connection you’d use to watch a different channel.

## Let someone watch

In **Settings → Users**, open the account and choose a profile. Under
**Can do → Live TV**, choose which channels the person can watch by
group. Allow **Record programs** if they should be able to record.

Ask them to [watch a channel](/docs/using-bosh/live-tv/) on their profile.
If they can record, have them schedule a program and play it back
after it ends to check the picture and sound.
