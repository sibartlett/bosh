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
   drive is disconnected. **The files are gone** is for files you’ve
   permanently removed.
3. If you just copied the file, wait at least a minute after the copy
   finishes. Bosh skips files that may still be changing.
4. When the folder is **Online**, choose **Scan now**. Wait for the scan
   to finish and check the file count.

## When a title says it can't play

If you delete a file, Bosh hides its title at the next scan, as if it had
been removed. Bosh keeps the file's details for a day. If you put the file
back in its place within that day, the title returns with its watch
progress, tracks and previews.

When a title shows **Can't play right now**, the message says why:

- **Its files are in a folder the server can't reach** means the drive
  or share is offline. Reconnect it and choose **Try again**. The title
  plays again when the folder is back.
- **Its files are missing** means the folder is online, but the files
  aren't in it. Bosh shows titles like this only when many files went
  missing at once, in case a drive or share is only partly connected.
  Put the files back, or forget them if they're gone for good.

To forget a title's files that can't play, sign in as an administrator
and open the title. Choose **The files are gone…** under the message, or
**More → Forget files that can't play** when some of its copies still
play. On a show's page, this forgets the files of every episode that
can't play. The dialog says how many files it forgets and what happens to
the title. Files that still play are kept, and nothing on disk is
touched.

When many files went missing from one folder, **Settings → Libraries**
shows how many on that folder's row. Choose **The files are gone…** there
to forget only the missing files. The folder's other files stay.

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

If many new movies have no posters or summaries, [check the TMDB connection](/docs/managing-your-server/libraries/#connect-to-tmdb).
