---
title: Set up your first library
description: Create your owner account, add a folder and play your first movie.
sidebar:
  order: 2
---

## Create your owner account

[Install the Bosh server](/docs/getting-started/install-bosh/) if you haven’t already,
then open the setup link. If prompted, enter the 12-character code from
the latest startup log and choose **Continue**. The code changes each
time you restart the server before creating your account.

Enter a **Sign-in name** and **Password**, then choose **Create account**.
You’ll use this account to manage the server and invite others.
In development builds, you can also enter an email address or leave it
blank. [Verify it later in Account → Email](/docs/managing-your-household/accounts-and-profiles/#verify-your-email-address).
You’ll still sign in with your sign-in name.

After you create the account, **Finish setup later** takes you to Home
for this visit. To pick up at the last step you opened, close the tab
and open Bosh again, or sign in as the owner in another browser.
You won’t need the setup code again.

## Name your server

On **Your server**, choose a name people will recognize when they sign in.
Check your country, time zone and preferred language for titles and summaries.

To match your movies and shows with their titles, summaries and artwork,
Bosh needs your own free key from The Movie Database (TMDB).
[Get an API key or read access token](/docs/integrations/tmdb/) and paste
it into **TMDB API key (optional)**. You can also leave this blank and add
a key later in **Settings → Connections**. Until then, movies and
shows play under the names of their files and folders.

Choose **Continue**. On **How do you want to start?**, choose **Start fresh**
to add your own folders. To keep your Plex watch history, follow
[Move from Plex](/docs/getting-started/move-from-plex/) instead.

In development builds, **Settings → Server → Show artwork behind sign-in**
lets you add a background from a title every profile can see. Leave it off
if you don’t want anyone to see a picture before signing in.

## Add a movie folder

Start with a folder that contains at least one movie. If you’ve already
finished setup, go to **Settings → Libraries → Add a library**.

1. Name the library and set **Kind** to **Movies**. You can’t change the
   library type later.
2. Select **Choose folder** (**Add a folder** in Settings) and browse to
   your movies. If you followed
   the [Docker instructions](/docs/getting-started/install-bosh/#docker),
   choose `/media/Movies` for movies stored in `/srv/media/Movies`.
3. Select **Use this folder**, then **Add library**. Bosh starts scanning
   the folder right away.

If you can’t find the folder, [check the path and permissions](/docs/managing-your-server/media-folders/).

## Play your first movie

In setup, you can choose **Add another library** while the scan runs.
Choose **Continue** to reach **Playback**. Keep the suggested limits
for now. In development builds, turn on **Look for TVs and speakers**
if you want to cast to devices on your network. If Bosh says devices can’t
reach it, or that it runs in Docker without the host’s network, casting
won’t work until you follow the note there. You can change this later in
**Settings → Network**.

Choose **Finish setup**. While the first scan runs, you’ll see how many
files are ready and, once Bosh can estimate it, how much time remains.
Choose **Go to Home**. If you see **Getting ready**, you can choose
**See the scan** to follow progress in **Settings → Libraries**.

As soon as a movie appears on Home, open its **Details** and choose
**Play**. The scan continues while you watch. Check the sound, then skip
ahead to make sure playback continues.

If the movie doesn’t appear on Home, check the scan progress in
**Settings → Libraries**. If the scan finished without finding your movie,
check that you chose the right folder and select **Scan now**. If the
movie is [still missing](/docs/troubleshooting/missing-media/#check-a-single-file),
check whether Bosh skipped the file.

If the movie appears but won’t play, [check playback on another title or device](/docs/troubleshooting/playback/).
