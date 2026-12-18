---
title: Set up your first library
description: Create the owner account, add a folder and play your first movie.
sidebar:
  order: 2
---

## Create your owner account

Open the setup link from [your server’s installation](/docs/getting-started/install-bosh/).
If Bosh asks for a code, paste the 12 characters from the latest startup
log and choose **Continue**. Restarting an unclaimed server changes the code.

Enter a **Sign-in name** and **Password**. You can give your profile a
different name. Choose **Create account**. This account manages the
server and everyone you invite.

## Name your server

On **Your server**, pick a name people will recognize when they sign in.
Check the language for titles and summaries, country and time zone.

A TMDB API key helps Bosh match movies and find artwork. Without one,
movies stay unmatched, but you can still play them. You can add the key
later in **Settings → Connections**.

Choose **Continue**. At **How do you want to start?**, choose **Start fresh**
to add folders yourself. If you want to keep your Plex history,
[move from Plex](/docs/getting-started/move-from-plex/) instead.

## Add a movie folder

Start with one folder containing a movie you know plays. If you’ve already
finished setup, open **Settings → Libraries → Add a library**.

1. Choose **Movies** for **Kind** and give the library a name. You can’t
   change its kind later.
2. Select **Choose folder** and open the folder as Bosh sees it.
   For example, the Docker setup maps `/srv/media/Movies` to `/media/Movies`.
3. Select **Use this folder**, then **Add library**. Scanning starts
   as soon as you add the library.
4. Add a separate **TV shows** library if you want one, then choose **Continue** in setup.

If the folder is missing, [check the path and permissions](/docs/managing-your-server/media-folders/).

## Play your first movie

On **Playback**, start with the suggested limits and choose **Finish setup**.
If Bosh finds no hardware encoder, it uses the processor for video conversions.

Select **Go to Home**, open the movie’s **Details** and choose **Play**. Check that you
can hear the sound and jump ahead. If Home is still empty, open the library
and check the scan in **Settings → Libraries**. After fixing a folder or
adding a file, choose **Scan now**.
