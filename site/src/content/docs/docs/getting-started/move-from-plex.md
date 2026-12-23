---
title: Move from Plex
description: Preview your libraries and watch history before you decide what to import.
sidebar:
  order: 3
---

## Before you connect

Sign in as a Bosh administrator. You’ll also need the Plex account that
owns the server. Keep Plex running and make sure Bosh can reach it and [read the same media files](/docs/managing-your-server/media-folders/).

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

Back in the same Bosh tab, select your Plex server and continue.

- **During setup**, finish **Playback** while Bosh prepares the preview.
  When it’s ready, select **Choose what comes over**.
- **From Settings**, Bosh takes you straight to **Libraries**.

## Decide what to import

1. **Libraries**. For each library, select the folder where Bosh can find
   the same files. For example, Plex might use `/movies` and Bosh might
   use `/media/Movies`. Turn off **Bring** for any library you want to skip.
2. **People**. Choose a Bosh profile for each person in your Plex Home or
   leave them out. If Bosh asks for someone’s Plex PIN, enter it to import
   their watch history. For a member with a Plex account, you can also
   choose **An account of their own**. A separate Bosh account starts
   with access to every library. Plex viewing limits don’t carry over.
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

- **Missing artwork.** If you chose **Your edits and artwork**, Bosh
  brings over pictures you picked or uploaded in Plex. It skips posters
  with a tool’s overlay and keeps pictures you chose in Bosh. If Plex
  wouldn’t give a picture, check that it opens in Plex. If Bosh couldn’t
  read artwork or labels, choose **Move in again** to retry.
- **More labels than fit.** Labels come with the library even if you
  skip edits. Each title has room for 50 labels. Bosh keeps existing
  labels first, then gives priority to ones that hide the title from
  imported profiles. A missing label can make a hidden title visible.
- **Libraries kept closed.** Check **People** for each new profile.
  Bosh leaves a library closed if you skipped it or it holds more here
  than Plex shared with that person. Even if Plex shared every library,
  the new profile gets only the ones you brought over. Existing profiles
  keep their Bosh limits.

For each separate account, open **Settings → Users** and
[set the main profile’s viewing limits](/docs/managing-your-household/viewing-limits/#open-a-profiles-limits)
before you set and share the password.

### Check a child’s access

1. Before widening any limits, open **Settings → Users**, choose the
   account and open the child’s profile.
2. On **Sees**, use [**Check a title**](/docs/managing-your-household/viewing-limits/#check-a-title)
   to look up a movie the child should see and one they shouldn’t.
   If you used labels to hide movies in Plex, pick one of those for
   the second check. On a small screen, choose **More** first.
3. Read the reason for each result. If the library is closed, Bosh
   doesn’t check labels. Before opening it, make sure the label you
   rely on appears both on the movie and under **Hide works with these
   labels** on the child’s profile.
4. [Restore any missing label on the movie](/docs/managing-your-household/viewing-limits/#label-a-movie-or-show).
   If it already has 50 labels, clear an unused one to make room.
   Check both movies again after any change.

### Check watch history and playlists

Resume a movie you started in Plex and check a favorite playlist.

If a smart collection lists unwatched shows, you’ll still see a show
you’ve started until you’ve watched every episode in your library.

If you keep watching in Plex, choose **Move in again** to update your
watch history. You can also use this option after fixing a missing folder or a problem reading from Plex
or after setting up Live TV in Bosh to import your recording rules.

:::caution[Undo restores the whole server]
Undo restores the backup Bosh made before the import. You’ll lose
everything you’ve changed in Bosh since then, including watch progress.
:::
