---
title: Move from Plex
description: Preview what Bosh can bring over while your Plex server keeps running.
sidebar:
  order: 3
---

## Before you connect

Use the Plex account that owns the server. A server shared with you can’t
be imported. Keep Plex running and make sure Bosh can reach it and
[read the same media files](/docs/managing-your-server/media-folders/).

Bosh reads Plex without changing it. Your files stay where they are.
Photo libraries, friends you share with and Plex settings such as remote
access stay behind. You can invite friends separately in Bosh.

## Connect to Plex

- **During setup**, choose **Bring over my Plex server** after
  [naming your server](/docs/getting-started/first-library/#name-your-server).
- **On an existing server**, open **Settings → Moving in**.

Choose **Sign in with Plex**. In the Plex window, sign in and choose
**Allow**. Back in Bosh, select your server and continue. If the window
doesn’t open, allow pop-ups for your Bosh server and try again.

During setup, finish the **Playback** step while Bosh looks through Plex.
When the preview is ready, select **Choose what comes over**.

## Decide what to import

1. **Libraries**. Check each folder. For example, Plex might see
   `/movies` while Bosh sees `/media/Movies`. Choose the folder that holds
   the same files. Turn off **Bring** for any library you want to leave out.
2. **People**. Check where each Plex Home member’s or managed user’s
   history will go. Choose a Bosh profile or leave someone out. Members
   with their own Plex account can have a separate Bosh account. If a profile needs a Plex PIN, enter it to include
   that person’s history.
3. **What to bring**. Choose watch history, resume points and ratings,
   collections and playlists, edits and artwork you chose, or recording rules.
   Recording rules need Live TV set up in Bosh.
4. **Check and move in**. Compare **Comes over** and **Stays behind**.
   Resolve any missing folders or PINs before you choose **Move in now**.

Bosh backs up its own server first. You can leave the page while the move runs.

## Check the result

In **Settings → Moving in**, select **See the report**. Check the counts for
each person and look for missing titles. In a familiar profile, resume a
partly watched movie and check a playlist. Set passwords in **Users** for
people who now have their own accounts.

If you fix a missing folder or keep watching in Plex, choose **Move in again**
to pick up changes. If you added Live TV later, this also lets you bring
over waiting recording rules.

:::caution[Undo restores the whole server]
Undo returns Bosh to the backup taken before the move. You lose changes
made in Bosh since then, including new watch progress.
:::
