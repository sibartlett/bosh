---
title: Watch on a TV
description: Cast to a TV, use your phone as a remote or navigate Bosh with a TV remote.
sidebar:
  order: 6
---

On a TV with a [compatible Jellyfin app](/docs/integrations/jellyfin/),
you can sign in and watch without casting. Bosh doesn’t support the
Jellyfin apps for Samsung Tizen or LG webOS. On those TVs, open
Bosh in the [TV browser](#use-your-phone-as-a-remote) or [cast a movie](#cast-a-movie).

## Cast a movie

Profiles on the server owner’s account can cast to Google Cast and
AirPlay devices, and so can those on accounts with **Lives here** on in
**Settings → Users**. If your TV is missing, ask an administrator to check
that, that casting is on in **Settings → Network** and that the server can reach the TV.

1. Open **Casting and remote control** in the top bar.
2. Under **Play goes to**, select your TV. If you’re already
   watching in this browser, playback moves to the TV.
3. To start a new movie, open it and choose **Play**. The button shows
   the TV’s name.
4. If AirPlay asks for a PIN, enter the code shown on the TV and choose
   **Pair and play**.

While the movie plays on the TV, **Play** on its page becomes **Pause** and
**Stop** is under it. To start over, open the menu beside it and choose
**From the start**.

### Move what you’re watching to the TV

1. In the player, open **Watch on another device** at the top. The button
   appears when Bosh finds a device you can use.
2. Select your TV. The movie or episode pauses here and goes on from the same
   place on the TV, with the same audio, subtitles and queue.

To stay in this browser while the TV starts, choose **Keep watching here**.
If the TV can’t play it, it goes on in this browser and Bosh says why.

[Try casting in the demo](/demo/works/tears-of-steel). Choose **Den TV**
and play the movie. The demo simulates the TV and its controls.

## Use your phone as a remote

If the TV has a browser, you can control Bosh there without casting.

1. Open Bosh in the TV browser and on your phone. Use the same account
   and profile on both. Leave Bosh open on the TV.
2. On your phone, open **Casting and remote control** and select the TV
   browser under **Play goes to**.
3. Start a movie from your phone. If the TV asks you to allow playback,
   confirm on the TV.
4. Open **Casting and remote control** again. Under **Now playing**,
   choose **Pause**, **Resume** or **Stop** for that TV.

To play your next movie on your phone, choose **This browser** under
**Play goes to**. The TV keeps playing until you stop it.

## Play on several devices in sync

Open Bosh in each browser on the same account and profile. Leave the
tabs open. You can play a movie, episode or [live channel](/docs/using-bosh/live-tv/#watch-together)
on up to 10 devices together. Offline downloads play on their own.

On servers with synchronized AirPlay playback, compatible Apple TVs
appear in the same checklist. If a TV needs to pair, cast to it on its
own first. Use the TV’s controls for its sound.

1. Open **Casting and remote control → Select multiple**.
2. Choose at least two devices. Include **This browser** to play here too.
   Choose **Use 2 devices** for one session. The number follows your selection.
3. Choose **Play** or **Resume** on a movie or episode, or choose
   **Watch** in the live guide. If a
   browser asks you to start playback or turn on sound, do that there.
4. In **Casting and remote control → Now playing**, check the device
   count. **Waiting** or **Catching up** changes to **In sync** when
   the players have settled.

Bosh learns how long each browser and Apple TV takes to start and
resume. It can use recent timings to help them start together next
time. When you watch a live channel on two Apple TVs, Bosh can show
**In sync** once their playback positions stay within 20 milliseconds
of each other for three seconds. A TV or speaker can still delay the sound.

Pause, resume, skip or stop in Bosh to control the whole group.
For movies and episodes, the players share one queue. Each browser keeps its own volume, quality,
audio and subtitles. If several players need the same video conversion,
Bosh converts the video once. A different quality, audio track or
subtitles drawn into the picture can require another conversion.
With **Automatic**, two browsers can pick different sizes. If the
server runs out of room, try the same quality on both.

To change who’s watching or mute one player, choose
**Devices** under **Now playing**, make your changes and choose
**Apply changes**. To join from an open player, choose **Watch on
another device** and then **Join** beside the group name. For a live
channel, stop what’s playing here first. Add this browser under
**Now playing → Devices** in any Bosh browser using the same profile.

For a paused movie or episode, a browser already playing another title waits
for you to resume before switching. If it’s showing a live channel,
stop the channel first or add the browser once the group resumes.

### Save a group for next time

1. Under **Select multiple**, choose the devices, then **Save group**.
   Enter a name and choose **Save group** again. Saving alone starts nothing.
2. Under **Device groups**, choose the name to send **Play** there.
   If a device is offline, confirm which available devices to use this
   time. If none are available, open Bosh on one and check again.
3. To change or delete a group, choose **Edit** beside its name.
   A session in progress keeps its original name and players.

Everyone on the account can use saved groups. If your profile has
viewing limits, you can still choose devices for one session, but only
a profile without those limits can save or edit groups.

When all members are available, you can also choose the group under
**More ways to play** on a title or **Watch on another device** in
the player. If a device drops out, reopen Bosh there and add it back
under **Now playing → Devices**. Check that it’s on the same profile
and can play the title.

## Find the right browser

Each browser with Bosh open is listed once, however many tabs it has.
Browsers you used in the last day come first. Others are under **More**.

If several look alike, such as two **Safari on Mac**, the line under each
says when it was last used. To give one a name of its own, open Bosh in
that browser, then select your profile picture, choose **Account**, open
**Apps and devices** and type a name under **This browser**. Bosh uses
that name everywhere the browser appears, including **Downloads**.
Renaming it in **Downloads → This device** changes the same name.

If Bosh plays in another tab of the browser you’re using, **Casting and
remote control** shows **Playing in another tab** under **This browser**,
with **Pause** and **Stop**.

## Use the TV remote

On the TV, select your profile picture and choose **TV mode** if it isn’t
already on. Use the arrow buttons to move between titles and press the
center button to select one. Move left to reach the sidebar.

To change a date or a time, press the center button, use the arrow
buttons, then press the center button again.

To return to the regular layout, select your profile picture and choose
**Exit TV mode**. Changing the layout doesn’t change where movies play.
