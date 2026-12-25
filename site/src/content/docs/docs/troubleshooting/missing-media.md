---
title: Find missing or mismatched titles
description: Check why a movie or episode is missing, appears under another name or has the wrong poster.
sidebar:
  order: 2
---

## Check what your profile can see

In the **Library** tab, choose **Clear filters** if you’ve applied any. Search for a few words from the title. If someone
else can find it, check that you’re using the right profile. Ask whoever
manages it to [check the title against your viewing limits](/docs/managing-your-household/viewing-limits/#check-a-title).

A result under **Not here** means the title isn’t in your available
libraries. If you see **Request**, you can [ask for it](/docs/using-bosh/request-a-title/).

If the file is already on the server, ask an administrator to follow the
steps below. Include the title, release year and, for a show, the season
and episode.

## Check the folder

1. Open **Settings → Libraries** and find the library that should contain
   the title. Check that the file is inside one of its folders.
2. If the folder is **Offline**, reconnect the drive or network share,
   [check access](/docs/managing-your-server/media-folders/#check-access)
   and choose **Check again**. Leave the library in place while the
   drive is disconnected. **Forget files…** is for files you’ve
   permanently removed.
3. If you just copied the file, wait at least a minute after the copy
   finishes. Bosh skips files that may still be changing.
4. When the folder is **Online**, choose **Scan now**. Wait for the scan
   to finish and check the file count.

## When a title says it can't play

If you delete the only copy of a movie, Bosh normally hides it at the
next scan. Put the file back in the same place within a day to recover
its watch progress, tracks and previews.

When a title shows **Can't play right now**, the message says why:

- **Its files are in a folder the server can't reach** means the drive
  or share is offline. Reconnect it and choose **Try again**. The title
  plays again when the folder is back.
- **Its files are missing** means the folder is online, but the files
  aren't in it. Bosh shows titles like this when many files went missing
  at once, or when the files were on a drive or share mounted inside the
  folder. Reconnect the drive or put the files back. Bosh looks for a
  reconnected drive every 10 minutes. To find the files sooner, choose
  **Scan now** in **Settings → Libraries**. If the files are gone for
  good, forget them.

If the files are gone for good, sign in as an administrator and open the
title. Choose **Forget files…** under the message, or **More → Forget files…**
if some copies still play. On a show’s page, this applies to every episode
that can’t play. Check the file count before confirming. Bosh keeps playable
copies and leaves the files on disk untouched.

When many files went missing from one folder, or a drive inside it is
disconnected, **Settings → Libraries** shows how many files are missing on
that folder's row and why Bosh is keeping them. If Bosh
can't find their drive, reconnect it. If you emptied or replaced the
drive, or the files are gone for good, choose **Forget files…** there to
forget only the missing files. The folder's other files stay.

If a request is stuck at **Adding to**, [check where Radarr or Sonarr
put the file](/docs/managing-your-server/connect-radarr-and-sonarr/#make-sure-arrivals-are-found).

## Check a single file

Open **Files with problems** in **Settings → Libraries**. If the file
appears there, read the reason. For example, if the copy was incomplete,
finish copying it and choose **Try again now**. The file leaves the
list when Bosh can read it.

If the file isn’t listed, check whether Bosh skipped it for one of
these reasons.

- The file is empty, still downloading or has an [unrecognized extension](/docs/reference/media-formats/#video-files).
- The file or a folder above it has a name starting with a dot.
- A folder in the library contains an `.ignore` file. Bosh skips that
  folder and everything below it.
- The video is in a folder called `Sample` or `Samples`. Bosh also skips
  small sample files such as `movie-sample.mkv`.

If you rename a file, follow the [naming examples](/docs/managing-your-server/media-folders/#name-movies-and-episodes)
and scan again. If it’s still missing, [check the scan log](/docs/troubleshooting/logs/#find-the-relevant-lines).

## Check the match

If the movie appears under the wrong name, use **Fix the match** on
that movie. If Bosh is waiting for you to pick a result, open
**Settings → Libraries → Needs a match**. [Compare the title and year](/docs/managing-your-server/libraries/#correct-a-match)
before choosing a match.

If many new movies have no posters or summaries, [check the TMDB connection](/docs/integrations/tmdb/#if-details-are-missing).
