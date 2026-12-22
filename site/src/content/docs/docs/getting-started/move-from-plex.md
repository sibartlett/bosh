---
title: Move from Plex
description: Preview your libraries and watch history before you decide what to import.
sidebar:
  order: 3
---

## Before you connect

You’ll need the Plex account that owns the server. Keep Plex running and
make sure Bosh can reach the Plex server and [read the same media files](/docs/managing-your-server/media-folders/).

Bosh leaves your files in place and makes no changes to Plex. Photo
libraries and settings such as remote access stay in Plex. If you share
your server with friends outside your Plex Home, you’ll need to invite
them to Bosh separately. Their watch history won’t transfer.

If you hide titles with a Plex label longer than 255 characters, shorten
it on the titles and in each person’s restrictions before you connect.
Bosh can’t use a longer label to hide titles.

## Connect to Plex

- **During setup**, choose **Bring over my Plex server** after
  [naming your server](/docs/getting-started/first-library/#name-your-server).
- **If you’ve finished setup**, go to **Settings → Moving in**.

Choose **Sign in with Plex**. Sign in and select **Allow** in the Plex
window. If the window doesn’t open, allow pop-ups for your Bosh server
and try again.

Back in the same Bosh tab, select your Plex server and continue. If you’re still in
setup, finish the **Playback** step while Bosh prepares the preview.
When it’s ready, select **Choose what comes over**.

## Decide what to import

1. **Libraries**. For each library, select the folder where Bosh can find
   the same files. For example, Plex might use `/movies` and Bosh might
   use `/media/Movies`. Turn off **Bring** for any library you want to skip.
2. **People**. Choose a Bosh profile for each person in your Plex Home or
   leave them out. Members with their own Plex account can have a separate
   Bosh account. If Bosh asks for someone’s Plex PIN, enter it to import
   their watch history.
3. **What to bring**. Select the items you want to import. **What everyone watched**
   includes ratings and where each person stopped watching. You can also
   bring over collections and playlists, edits and artwork, and recording rules.
4. **Check and move in**. Compare **Comes over** with **Stays behind**.
   Choose each missing folder or go back to **Libraries** and turn off
   **Bring** for that library. Enter any missing PINs for the history
   you want to keep, then choose **Move in now**.

Bosh makes a backup before it starts the import. You can leave the page
while the import runs.

## Check the result

In development builds, open the bell and choose the completed move to
see its report. You can also go to **Settings → Moving in → See the report**.
The report stays available for a week. If the move stopped, open
**Settings → Moving in** to see why and what came over.

Check each person’s totals and look for missing titles. Under **Edits and artwork**,
you can see how many titles kept the earlier date you added them to Plex.

Resume a movie you started in Plex and check that a favorite playlist has the titles you expect. If you created separate accounts,
set their passwords in **Users**.

If a smart collection lists unwatched shows, you’ll still see a show
you’ve started until you’ve watched every episode in your library.

If you keep watching in Plex, choose **Move in again** to update your
watch history. You can also use this option after fixing a missing folder or a problem reading from Plex
or after setting up Live TV in Bosh to import your recording rules.

:::caution[Undo restores the whole server]
Undo restores the backup Bosh made before the import. You’ll lose
everything you’ve changed in Bosh since then, including watch progress.
:::
