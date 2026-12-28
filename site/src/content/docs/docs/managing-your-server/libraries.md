---
title: Manage libraries and metadata
description: Add more media and correct the titles, summaries and artwork people see in Bosh.
sidebar:
  order: 2
---

## Add a folder or a library

As an administrator, open **Settings → Libraries**. Decide who should
see the new files before you add them.

- To put more movies in an existing library, choose **Edit** beside
  that library, then **Add a folder**. The same viewing limits apply
  to the new movies.
- For TV shows or a different audience, choose **Add a library**.
  Give it a name, choose the kind and [select a folder](/docs/managing-your-server/media-folders/).
  After adding it, [check who has access](/docs/managing-your-household/viewing-limits/).

If you’ve added files to a folder Bosh already watches, wait at least
a minute after copying finishes, then choose **Scan now**. Follow the
scan, title lookup and artwork in [Activity → Tasks](/docs/managing-your-server/manage-background-work/#wheres-the-movie-i-added).

If a file is missing, [check the scan results](/docs/troubleshooting/missing-media/#check-a-single-file).
If the whole folder is **Offline**, reconnect the drive and choose **Check again**.
If you deleted files and their titles still show, [forget the files](/docs/troubleshooting/missing-media/#when-a-title-says-it-cant-play).

## Use details saved beside a video

If you have an NFO file with details about a video, give it the same
name as the video and put it in the same folder. For example, put
`Alpha (2025).nfo` beside `Alpha (2025).mp4`. After the scan, open
the movie to check the cast.

Bosh reads the movie’s actors and their roles. Anyone who can see the
movie in a Jellyfin app can also see its tags. Use
[labels and viewing limits](/docs/managing-your-household/viewing-limits/)
to control who can watch it.

An episode’s NFO file can give it an age rating. Jellyfin apps can
filter by that rating. Bosh uses the show’s rating for viewing limits.

## Connect to TMDB

[Connect The Movie Database (TMDB)](/docs/integrations/tmdb/) to look
up titles, summaries and artwork. If **Settings → Connections** already
shows **Working**, [check a movie](/docs/integrations/tmdb/#check-a-movie).

## Correct a match

For a movie or show Bosh couldn’t identify, go to **Settings → Libraries →
Needs a match**. A show is listed once, by its folder, and your choice
covers all its episodes. If Bosh picked the wrong title, open its
menu and choose **Fix the match**.

1. Compare titles and release years. For example, you might have the
   1984 version of *Dune* instead of the 2021 film. If the right movie
   is missing, use **Search again** with the title and year.
2. Follow the steps for the screen you’re on.
   - **Needs a match** — To search by TMDB number, expand **Not these?**
     if necessary, enter the number under **Enter an id** and choose
     **Look up** to preview the result. If **Also match** is checked,
     clear it to change only this movie. Select **Choose** beside the
     right result.
   - **Fix the match** — Select **Choose** beside a search result.
     If you use **Enter an id** instead, double-check the number on
     the movie’s TMDB page first. **Look up** applies the match
     immediately and can merge the movie with another in your library.
3. Open the movie in your library to check the title and poster.

If the match is right and you just want to change the summary, choose
**Edit details** from the movie’s menu, make your changes and choose **Save**.
A rating shows the country it’s for. One you type is for your server’s country.
