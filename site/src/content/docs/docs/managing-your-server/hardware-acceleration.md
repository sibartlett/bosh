---
title: Use hardware acceleration
description: Let your graphics hardware convert video for devices that can’t play the original file.
sidebar:
  order: 3
---

## Check what Bosh found

Sign in as an administrator and open **Settings → Playback**. Under
**Transcoder**, look for **Hardware found**. Bosh tests the available
video encoders when it starts and picks one automatically.

If your device can play the original file, Bosh can send it directly.
You won’t see the server converting video while that happens.

## Give Bosh access to the hardware

If **Hardware found** says **None**, check the steps for your installation.
Wait until nobody is watching before restarting Bosh.

### Docker on Linux

For Intel or AMD graphics, run `ls -l /dev/dri` on the host. Look for a
device such as `renderD128`. If there’s none, check the graphics driver
on the host first.

1. Run `stat -c %g /dev/dri/renderD128` with your device’s name to find
   its group number.
2. In `deploy/docker`, create a `compose.override.yaml` file or merge
   these settings into your existing override. Replace `109` with the
   number you found.

   ```yaml wrap
   services:
     bosh:
       devices:
         - /dev/dri:/dev/dri
       group_add:
         - "109"
   ```

3. Set the [same environment variables you used at installation](/docs/getting-started/install-bosh/#docker),
   unless you [keep them in `.env`](/docs/reference/configuration/#with-docker-compose).
   Then run `docker compose up -d`.

For NVIDIA or Rockchip, follow the [device instructions for the Bosh image](https://github.com/sibartlett/bosh/blob/main/deploy/docker/README.md#hardware-transcoding).

### Synology

On a NAS with Intel integrated graphics, install **SynoCli Video Driver**
from SynoCommunity alongside FFmpeg. Restart Bosh in **Package Center**.

### Linux without Docker

Make sure the account running Bosh has access to the graphics device
and your FFmpeg build supports its encoder. If you change group membership,
start a new login session before starting Bosh again.

## Check a conversion

1. Return to **Settings → Playback**. Check **Hardware found** and
   make sure **Video conversion** is on.
2. Stream a 1080p movie in the Bosh web player. If a download starts
   playing, choose **Settings → Stream instead** while connected to Bosh.
3. Open **Settings → Quality** in the player. Bosh remembers your
   choice for this profile on this device. Note the current setting,
   then choose **4 Mbps 720p**.
4. While the movie plays, open [Activity → Now playing](/docs/managing-your-server/monitor-your-server/#whos-watching-right-now)
   in another tab. Find your device and look for **Video Transcoding**
   or **Video and Audio Transcoding**.
5. Return to **Settings → Quality** in the player and restore your
   previous setting.

Either label confirms that Bosh is converting the video. If the
hardware can’t encode the format you need, Bosh can still use the processor. The
[Dashboard](/docs/managing-your-server/monitor-your-server/#was-the-server-busy-when-playback-stalled)
shows hardware use across the server. It can’t tell you which encoder
handled this movie.
