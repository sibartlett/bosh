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
   their watch history.

   If [password sign-in](/docs/managing-your-server/single-sign-on/#turn-off-password-sign-in)
   must stay off, choose a profile or leave the person out. Creating
   a separate account can turn password sign-in back on for the whole
   server because the new member has no other way to sign in.

   For a member with a Plex account, **An account of their own** gives
   them a separate Bosh sign-in and access to every library. Plex viewing
   limits don’t carry over to that account.
3. **What to bring**. Select the items you want to import. **What everyone watched**
   includes ratings and where each person stopped watching. **Your edits and
   artwork** includes the movie or show Plex matched each title to. You can
   also bring over collections and playlists, and recording rules.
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

If Bosh restarts during the import, sign in with Plex again to carry on.
Use the account that owns the Plex server. An account the server is only
shared with can’t carry on the move or start it again.

Check each person’s totals and look for missing titles. Under **Edits and artwork**,
you can see how many titles kept the earlier date you added them to Plex.

- **Matches.** If you chose **Your edits and artwork**, titles you
  matched by hand in Plex keep that match here. Matches you made in Bosh
  stay as they are. Without a
  [TMDB key](/docs/integrations/tmdb/), Bosh holds on to
  Plex’s matches until you add one. If TMDB doesn’t know a match or Bosh
  couldn’t ask, the report lists the title. Add your key or wait for TMDB,
  then choose **Move in again**, or [fix the match](/docs/managing-your-server/libraries/#correct-a-match) in Bosh.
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

### Give someone their own sign-in

Follow these steps for each separate account you created during the move.

1. Open **Settings → Users**, choose the account and
   [set the main profile’s viewing limits](/docs/managing-your-household/viewing-limits/#open-a-profiles-limits).
2. Return to the account. Under **Signing in**, choose **Set a new password…**.
3. Privately share the **Sign-in name** shown there and the temporary
   password. Bosh may have added a number to the name. The person
   chooses a new password the first time they sign in.

### Check a child’s access

1. If the child is on your account, switch to your main profile first.
   Open **Settings → Users**, choose the account and open the child’s
   profile before widening any limits.
2. On **Sees**, choose **More** if you’re on a small screen.
   Use [**Check a title**](/docs/managing-your-household/viewing-limits/#check-a-title)
   to look up a movie the child should see and one they shouldn’t.
   If you used labels to hide movies in Plex, pick one of those for
   the second check.
3. Read the reason for each result. If Bosh hides a movie because its
   library is closed, it stops before checking labels. Check any label
   you rely on before opening the library.
4. Make sure the label appears on the movie and under **Hide works with
   these labels** on the child’s **Sees** tab. If the list is closed,
   choose **Add labels** or **Change** under **Labels**.
5. [Restore any missing label on the movie](/docs/managing-your-household/viewing-limits/#label-a-movie-or-show).
   If the movie already has 50 labels, clear an unused one to make room.
   Check both movies again after any change.

### Check watch history and playlists

Resume a movie you started in Plex and check a favorite playlist.

A collection holds up to 10,000 titles and a playlist up to 5,000. If one
from Plex has more, Bosh brings as many as fit, in Plex’s order, and the
report tells you which list is full.

A smart playlist keeps its Plex filter where Bosh can match it, and looks
only in the library it used on Plex. The report says which ones came as
an ordinary list instead, and why. If a later version of Bosh can match the
filter, moving in again makes that list smart, unless you’ve changed it in
Bosh.

If a smart collection lists unwatched shows, you’ll still see a show
you’ve started until you’ve watched every episode in your library.

If you keep watching in Plex, choose **Move in again** to update your
watch history. You can also use this option after fixing a missing folder or a problem reading from Plex.

If your recording rules were waiting for Live TV, set it up in Bosh. Once its
guide has programs, **Settings → Live TV → Providers** offers **Move in again**
to import them.

:::caution[Undo restores the whole server]
Undo restores the backup Bosh made before the import. You’ll lose
everything you’ve changed in Bosh since then, including watch progress.
:::
