---
title: Get metadata from TMDB
description: Match a movie with its title, release year, summary and artwork from The Movie Database (TMDB).
sidebar:
  order: 0.75
---

## Get a key or read access token

If you’ve already set up a [development build of Bosh](/docs/getting-started/install-bosh/),
open **Settings → Connections** as an administrator. Some builds come
with a key. If TMDB says **Working**, [try a lookup](#check-a-movie).

1. On a computer, sign in to TMDB or create an account. Open
   [API in your account settings](https://www.themoviedb.org/settings/api).
2. If you don’t have a key, [request one](https://developer.themoviedb.org/docs/getting-started).
   Review the terms and complete the application. For a home server,
   describe how you’ll use Bosh to look up your own library.
3. Return to **API** and copy either the **API Key** or the
   **API Read Access Token**. Bosh accepts [either one](https://developer.themoviedb.org/docs/authentication-application)
   anywhere it asks for a TMDB key. Paste just the value, without
   `api_key=` or `Bearer`. Keep it private.

## Add the key in Bosh

You can skip this step and play movies under their file names.
Shows can still match through TVmaze.

- **During first setup**,
  paste it into **TMDB API key (optional)** on **Your server** and
  choose **Continue**. If the field is missing, Bosh already has a key.
  On **How do you want to start?**, [finish setting up your first
  library](/docs/getting-started/first-library/#name-your-server)
  before checking the connection.
- **After setup**, open **Settings → Connections**. Under **TMDB**,
  paste it into **TMDB API key**, **Your own key** or **Replace your
  key**, then choose **Save**. If the environment sets the key,
  [change it in Compose](#use-docker-compose) instead.

Bosh checks with TMDB before saving. In **Settings → Connections**,
look for **Working** and, if you supplied a key, its last four
characters. Then [check a movie](#check-a-movie).

## Use Docker Compose

To set the key at startup instead, add this line to
[the Compose `.env` file](/docs/reference/configuration/#with-docker-compose).

```sh wrap
BOSH_TMDB_API_KEY=your-key-or-token
```

Replace the example with your key or token. Keep the output of `docker compose config`
private because it includes the value.

To keep the key out of that output, use a Docker secret instead.

1. In `deploy/docker`, create a private `secrets` folder. Save the
   value alone in `secrets/tmdb_key`. Make sure the user running Bosh
   can read it. Remove `BOSH_TMDB_API_KEY` from `.env` and your shell.
2. Create `compose.override.yaml` beside `compose.yaml` or merge these
   entries into your existing file.

   ```yaml wrap
   services:
     bosh:
       environment:
         BOSH_TMDB_API_KEY_FILE: /run/secrets/tmdb_key
       secrets:
         - tmdb_key
   secrets:
     tmdb_key:
       file: ./secrets/tmdb_key
   ```

For either method, run `docker compose up -d` from that folder. Check
**Settings → Connections** for **Working** and the note that the
environment sets the key. To use the saved or built-in key again,
remove the variable and any secret mount you added, then run the
command again.

## Check a movie

1. Open a movie’s menu and choose **Fix the match**. For an unmatched
   movie, start in **Settings → Libraries → Needs a match**.
2. Under **Search again**, enter a title and year, such as *Dune*
   and `2021`, then choose **Search**. In **Needs a match**, expand
   **Not these?** if the fields are hidden. Seeing results checks the
   lookup without changing the movie.
3. If the match is wrong, [choose the right version](/docs/managing-your-server/libraries/#correct-a-match).
   Open the movie and check the year, summary and poster.

## If details are missing

- **One wrong title.** Check the [file name and year](/docs/managing-your-server/media-folders/#name-movies-and-episodes).
  For a remake, [correct the match](/docs/managing-your-server/libraries/#correct-a-match)
  using the release year or the number from the right movie’s TMDB page.
- **Right title, missing poster.** Check whether TMDB has a poster for
  that movie. If summaries appear but many posters are missing, check
  that the server can reach `image.tmdb.org` over HTTPS.
- **No results across the library.** Check **Settings → Connections**.
  For **No key** or a refused key, copy the full value again. If Bosh
  can’t reach TMDB, [check DNS and network access](/docs/troubleshooting/connections/#bosh-cant-find-an-outside-service)
  to `api.themoviedb.org` and check [TMDB’s status](https://status.themoviedb.org/).
  Try the lookup again once the connection works.
