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

If you’ve added files to a folder Bosh already watches, choose **Scan now**
to find them right away. If a file is missing, [check the scan results](/docs/troubleshooting/missing-media/#check-a-single-file).
If the whole folder is **Offline**, reconnect the drive and choose **Check again**.
If you deleted files and their titles still show, [forget the files](/docs/troubleshooting/missing-media/#when-a-title-says-it-cant-play).

## Connect to TMDB

Bosh can look up metadata such as a movie’s release year, poster and
summary on The Movie Database (TMDB).

Open **Settings → Connections**. If TMDB says **Working**, you’re ready
to look up titles. If it says **No key**, follow **Get a key at themoviedb.org**.
Paste your **TMDB API key** into Bosh and choose **Save**. Check that the
status changes to **Working**.

If you run Bosh with Docker Compose, you can
[keep the key with your other settings](/docs/reference/configuration/#set-your-tmdb-key-with-docker-compose)
instead.

## Correct a match

For a movie Bosh couldn’t identify, go to **Settings → Libraries →
Needs a match**. If Bosh picked the wrong movie, open the movie’s
menu and choose **Fix the match**.

1. Compare the titles and release years. For example, you might have
   the 1984 version of *Dune* instead of the 2021 film.
2. If the right movie is missing, use **Search again** with the title
   and year. If you know the TMDB number, use **Enter an id**.
3. Select **Choose** beside the right result. Open the movie in your
   library to check the title and poster.

If the match is right and you just want to change the summary, choose
**Edit details** from the movie’s menu, make your changes and choose **Save**.
