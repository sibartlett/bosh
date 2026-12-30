---
title: Watch with Jellyfin apps
description: Start a movie in Bosh and pick it up on your TV or phone.
---

## Find your server

Choose an app with its own sign-in screen, such as Swiftfin on iPhone
or Apple TV. See [where to start in Swiftfin, Moonfin or Infuse](#where-to-start-in-your-app).

On Android phones and iPhones, the official Jellyfin mobile apps load
the server’s web interface. If you see Bosh’s sign-in page or the app
times out, open Bosh directly in your browser or try one of the apps below.

Bosh doesn’t support the Jellyfin apps for Samsung Tizen or LG webOS.
Both use Jellyfin’s web interface, which needs server features Bosh
doesn’t provide. On those TVs, [open Bosh in the TV browser or cast from another device](/docs/using-bosh/watch-on-tv/).

You’ll need an account on a [development build
of Bosh](/docs/getting-started/install-bosh/). Sign in to Bosh in a
browser on your phone or computer. Keep that tab open to approve the app.

**Using Moonfin?** Use [HTTPS](/docs/managing-your-server/https/) with
a server you trust, even at home.
Moonfin can send your personal TMDB and MDBList API keys automatically
when it syncs settings. To keep them off the server, remove them from
Moonfin before signing in. See [who can read your keys](#personal-keys-in-moonfin).

1. On your home Wi-Fi, open the app’s server list. Choose your Bosh
   server by name. If the app asks for a server type, choose **Jellyfin**.
2. If the server doesn’t appear, enter the address that opens Bosh
   on another device. Include `https://` and any port. Apps other than
   Moonfin can also use a local address such as `http://bosh.home.arpa:2674`
   on a trusted home network. Use your own server name or IP address.
   On a TV, `localhost` points to the TV itself.
3. Look for the app’s sign-in screen. If the app can’t connect,
   [check the connection](/docs/troubleshooting/connections/#a-jellyfin-app-cant-find-bosh).

Away from home, enter the [HTTPS address](/docs/managing-your-server/away-from-home/)
the owner gave you. Automatic discovery only works on the local network.

### Where to start in your app

- **Swiftfin** — On iPhone or Apple TV, connect to the server and
  look for [Quick Connect](#use-quick-connect) on the sign-in screen.
- **Moonfin** — Look under **Discovered Servers** or choose
  [**Add Server → Server Address**](https://github.com/Moonfin-Client/Moonfin-Core/wiki/Getting-Started).
  Check that the address starts with `https://` before signing in.
  For Quick Connect, enter the digits in Bosh.
- **Infuse** — On Apple TV, open **Settings → Shares**. On iPhone
  or Mac, open **Settings → Add Files**. Choose
  [**Add Media Server**](https://support.firecore.com/hc/en-us/articles/360006462093-Streaming-from-Plex-Emby-and-Jellyfin)
  and select **Jellyfin**. Use an [app password](#use-an-app-password)
  when asked for a name and password.

### Watch on Roku

Try Jellyfin for Roku. Bosh doesn’t test this app before each release.
[Find your server](#find-your-server), then [choose a profile](#choose-a-profile)
and [check that your movie resumes](#check-playback-progress) on both devices.

## Choose a profile

Each sign-in connects the app to one Bosh profile, with its own
viewing limits, lists and playback progress. If the app supports
multiple users, sign in separately for each profile you want to add.
On a shared TV, add only profiles everyone using the TV should have
access to.

Your usual sign-in name and password open your main profile if Bosh
allows password sign-in and your account has no second step. Use
Quick Connect or an app password for any other profile, for two-step
sign-in or if you sign in without a password.

### Use Quick Connect

1. Choose **Quick Connect** in the app. Leave the six digits on screen.
   Only approve a code you can see on your own device. Never enter
   one someone sent you.
2. In Bosh on your phone or computer, open **Account → Quick Connect**.
   Enter the code and choose **Continue**. After 10 minutes, you’ll
   need a new code from the app.
3. Check the app, device and location. Under **Sign it in as**, choose
   your profile and enter its PIN if asked. Choose **Approve as** only
   if it shows the right name. The app should sign in on its own.

If Quick Connect is missing, an administrator can check **Settings →
Other apps → Quick Connect**. If the app only asks for a name and
password, make one for it in Bosh.

### Use an app password

1. In the browser, switch to the profile you want to watch with.
   Open **Account → Apps and devices → New app password**.
2. Name it for the app and device, such as **Infuse on the living room
   TV**. Choose **Make the password**.
3. In the app, enter the account sign-in name and password Bosh
   shows you. Check the profile in Bosh before choosing **Done**.
   You’ll only see the password once.

If you lose the password, choose **End** beside it in **Apps and
devices** and confirm. This signs out every app that used it. Make
a new one for each app you still use.

### Languages, subtitles and autoplay

If your app asks Bosh for a list of audio and subtitle languages, it
gets the languages by their English names. Look for **Portuguese**, for
example, if you don’t see **Brazilian Portuguese**.

Some apps save your language choices and when to show subtitles to
your Bosh profile. Check **Account → Profile → Languages** in Bosh
on the same profile. If the app offers a choice Bosh doesn’t have,
such as **Any language**, your settings stay as they were.

Apps that use Jellyfin’s **Play next episode automatically** setting
share it with **Account → Profile → Playing → Autoplay** in Bosh.
Changing it in either place updates the other.

### Use Moonbase in Moonfin

Bosh supports Moonbase automatically after you sign in. You can use
**My Rating**, set a personal order for titles in a collection and see
similar titles under **More Like This**.

Use Moonfin’s **Settings Sync** to share your theme, built-in Home
rows, [TMDB lists](#find-tmdb-lists-on-moonfin-home), clock, autoplay
and subtitle choices. Moonfin can also send [personal keys](#personal-keys-in-moonfin).
These settings leave your Bosh player and Home unchanged. Bosh skips
other custom rows and device settings such as download limits and
notifications.

1. In Moonfin, open **Settings → Settings Sync**. Choose **Global** to
   share choices across devices or **Desktop**, **Mobile** or **TV** to
   override them for that type of device.
2. Choose **Save** on the device with the settings you want to keep.
   Moonfin can send all its choices at once, including ones it inherited.
3. On another device signed in to the same Bosh profile, select the
   same target and choose **Load**. Check a setting you changed.
   Moonfin Web 3.2.0 can report success when a save failed. If the change
   is missing, check the profile and connection, then try saving again.

To use Global settings again on TVs, for example, choose **TV** and
**Reset TV Profile**. **Resetting Global clears all four sets of saved
choices.** A device that was offline can send its old choices back later.

### Personal keys in Moonfin

When Moonfin sends your TMDB or MDBList key with settings, Bosh saves
it automatically. Bosh encrypts the keys on disk and can decrypt them.
Anyone who runs the server or handles HTTPS for it can read them.
Any app signed in to your Bosh profile through Jellyfin can ask for
them, even on a shared device. Other profiles can’t, including other
profiles on your account.

Keys follow the same Global and device choices as your settings.
Bosh never gives Moonfin the server’s TMDB key or uses your keys for
its own lookups. Clearing a key in the app leaves the saved copy on
the server.

To remove saved keys, clear local copies from **every device** first.
A device that keeps a key can send it back after a reset. In
**Settings Sync**, reset the device type to remove its overrides, or
reset **Global** to clear all saved keys and settings for this profile. Older
[backups](/docs/managing-your-server/backups/) can still restore the
encrypted keys. If someone else may have a copy, revoke the key with
the provider.

### Find reviews and episode ratings in Moonfin

If the server has a [working TMDB connection](/docs/integrations/tmdb/),
Moonfin can show reviews, episode scores, upcoming episodes and studio
logos for titles your profile can see. You don’t need to enter the server’s
key in Moonfin. If details are missing, ask an administrator to
[check the connection and the match](/docs/integrations/tmdb/#if-details-are-missing).

### Find TMDB lists on Moonfin Home

For TMDB charts, your profile needs access to the whole catalog and
permission to request movies and shows. The server needs a working
TMDB connection and a library that takes requests for each kind. If
you can request only one kind, lists and previews can still show
titles of that kind.

1. In Moonfin, open **Settings → Appearance → Home Screen → Custom Rows**.
2. Choose **Add a New Custom Home Row**, then **TMDB**. Enter the number
   of a public TMDB list or movie collection. Give the row a name and save it.
3. Check Home. After a sync, look for a name such as **TMDB list 123**.
   Bosh keeps the number and sort order and replaces the name you entered.

Moonfin can show a key warning even when the server has a working
connection. You don’t need a personal key for these lists. An empty row
can disappear, and Moonfin can keep an older list for a day. Try refreshing
it with **Home Screen → Refresh Custom Rows** and check which profile
you signed in with. Bosh doesn’t supply
IMDb, MDBList, JustWatch or Letterboxd rows.

**More Like This** and **Since You Watched** can use similar titles in
your libraries. If you choose online recommendations and enter your own
key, Moonfin can ask TMDB directly. Bosh’s profile limits don’t apply
to those requests.

### Download a smaller copy in Moonfin

If your Moonfin app offers download quality, choose **Original** for
the file as it is or a lower quality to save space. For a smaller copy,
your profile needs permission to convert video and to
[download in Moonfin on this device](/docs/managing-your-household/download-permissions/#allow-downloads-in-moonfin).
Start the download in the app where you want to watch it. In Moonfin
Web, choose **Original**.

Bosh sends the video as it converts. The app may show an estimate
once conversion is under way. Wait for the download to finish and
try playing it offline before you leave. If the connection breaks,
start the download again. A converted copy starts from the beginning.

### Library order and Home

If an app saves a new library order to the server, you’ll see that order
in Bosh on the same profile. Libraries you hid from Home stay off
Bosh Home, but apps can still list them. Changing the app’s Home
sections leaves your Bosh Home rows alone.

Some apps save your sort order for titles and other display settings
on the server. Bosh remembers those choices for the next time you
sign in to that app with the same profile.

### Find a collection or playlist

Look alongside your libraries for **Collections**, **Box sets** and
**Playlists**. Bosh shows each folder when it has something for your
profile. Playlists are private to the profile that made them.

If a playlist is missing, open **Account → Apps and devices** on your
main profile in Bosh. Check the profile beside the app’s name.
If it’s the wrong one, [sign in to the app with the profile that
made the playlist](#choose-a-profile).

Only administrators can create or edit collections. If you have just
one movie or TV library, Bosh uses it for an empty collection. If you
have several, choose a library in the app or start the collection with
a title from the library you want. All the titles you add must be in
that library.

### Library pictures

Apps that show a picture for each library get one made from the posters of
its best rated movies or shows. Bosh makes it and keeps it up to date, so
there’s nothing to set.

Everyone sees the same picture, so it only includes titles that every
profile with that library may watch. If a library has no picture, its
titles may have no posters yet, or its profiles’ limits may leave nothing
they can all watch. If a profile can’t watch anything in a library, turn
that library off for the profile.

### Search

Searching in an app can find your collections, box sets, playlists and
Live TV channels as well as movies and shows. Each app chooses which of
these it shows in its results.

### Record live TV

If your app supports recording, choose a program in its guide. An app
can ask Bosh for recording settings before you pick a program. Nothing
goes on the schedule until you choose what to record.

In Bosh, check **Live TV → Recordings → Coming up** on the same profile.
If the app has no recording controls, [check your profile’s recording
permission and schedule the program in Bosh](/docs/using-bosh/live-tv/#record-a-program-or-series).

## Check playback progress

Use the same Bosh profile in your browser and the app. Choosing a
profile for the app with Quick Connect doesn’t switch your browser
to that profile.

1. In your browser, play a movie to about 10 minutes in and stop.
2. In the app, open the same movie and edition. Resume near the
   10-minute mark and stop at about 20 minutes, well before the end.
3. Reopen the movie in Bosh. It should resume at the later point.

Bosh saves your place from the one-minute mark, whether you watch
in the app or the browser. It counts a play when you reach 90% of
the video. If Bosh recognizes an earlier start to the end credits,
it counts the play there.

An app that loses its connection can miss changes you make on other
devices. After it reconnects, refresh the library and reopen the movie
to see your latest saved position. Refresh collections, favorites and
watched marks too if they look out of date.

If the time is wrong, check which profile you used in the browser.
On your main profile, open **Account → Apps and devices** to see
which profile the app uses. If the browser was on the wrong profile,
switch profiles and try again. Only end the app’s sign-in if it’s on
the wrong profile. Then approve a fresh code or make an app password
for the profile you want.

### Sync watch history

Sign your sync tool in to the profile you want to update. A tool
signed in as an administrator can read and change watch history,
favorites and ratings for other profiles too.

Each time a tool marks a title played with a date, Bosh counts
another play. To correct a date without adding a play, have the tool
update only `LastPlayedDate` in `UserData`. Marking a title played or
unplayed in an app clears its resume point. A tool can also set the
play count, date and position separately in `UserData`, even for a
position in the first minute.

If a sync tool gets error 400 when updating `UserData`, Bosh leaves
the whole update unsaved. Check that the tool sends dates like
`2024-05-06T12:34:56Z` and uses `true` or `false` without quotes for
`Played`, `IsFavorite` and `Likes`. Correct the values and try again.

## Join a video with SyncPlay

On a development build with SyncPlay, you can keep watching on one
screen and add another. You need an app with its own **SyncPlay** menu.
Bosh doesn’t include Jellyfin Web. If your app uses Jellyfin Web 12.4,
look for **Join group** and **Leave group** in that menu.

1. In Bosh, start a movie or episode in a browser, on an Apple TV
   over AirPlay or on [several devices together](/docs/using-bosh/watch-on-tv/#play-on-several-devices-in-sync).
   Leave the video playing.
2. On the second device, sign in to the app with the
   [same profile](#choose-a-profile). Open **SyncPlay**, choose the
   playing device or group and select **Join**.
3. Check that the second screen starts at the same place. Pause or
   seek on either screen to change playback for everyone. Use **Up next**
   in Bosh to change the queue or skip ahead if the app hides **Next**.
4. Choose **Leave** in SyncPlay to stop watching on this device.
   **Stop** in the group controls ends playback for everyone.

If the list is empty, check the profile and resume the video in Bosh.
An app may say you can’t create a group. Start playback in Bosh first.
If joining fails, close other tabs of the app and reopen the list.
After a disconnect, open a fresh list and join again. If the app still
shows **Leave group**, choose it first and reopen **SyncPlay**.

## Saved groups in Home Assistant

Home Assistant’s Jellyfin integration shows a saved Bosh group as
one player, even when it’s idle. This needs a development build with
device groups and synchronized playback on every player. If your build
doesn’t let you save a group yet, you can only use individual players.

1. [Make an app password](#use-an-app-password) for the Bosh profile
   that starts playback.
2. Add the Jellyfin integration in Home Assistant. Enter your Bosh
   server address, account name and app password.
3. Choose the group by name and play a movie. Pause it and check
   that all screens pause at the same place. Change volume, audio
   and subtitles on each device separately.

If the group can’t start, check that every player is connected and
using the right profile. Home Assistant can’t ask which rooms to leave
out, so Bosh waits for all of them. If a player takes more than ten
seconds to get ready, try again when it’s connected.

Renaming a group keeps the same player. Home Assistant may still
show the old name. Deleting a group makes its player unavailable in
Home Assistant. If the movie is still playing, stop it on one of
the devices.

## What works in each app

Bosh’s automated tests replay requests from Swiftfin and Infuse for
sign-in, browsing, playback and progress, and from Moonfin for remote
control and downloads. Tests also check which player gets a command. They can’t
confirm which features work on your device or version of the app.

To control playback from another app, use the same Bosh profile
on both devices. Keep the player open and connected. If your remote
offers to show a movie’s details on another device, choose the player
where you want to see them. Both apps need access to the movie.
If nothing opens, check the profile on each device. Some players
accept playback controls but can’t open details from a remote.
In that case, open the movie’s details on the player itself.

If an app cancels a video conversion during playback, Bosh stops
sending video to that app. If other players in SyncPlay still need
the conversion, Bosh keeps it running for them. Canceling alone doesn’t mark
the video watched or change your resume point. The app needs to
report where you stopped for Bosh to resume there.

If progress only updates in one direction, try the same movie in
the [Bosh web app](/docs/using-bosh/install-the-web-app/). Use Bosh
in a browser for server settings. Metadata editing isn’t available
through these apps.
