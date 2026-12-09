# Offline downloads in the web client

Status: **under consideration** ([PLAN.md](../../PLAN.md#under-consideration)).
Not committed; kept as a design so the decision to take it on starts from
something. Builds on converted downloads
([playback.md](../playback.md#converted-downloads)), designed for the
native apps of phase 6, and brings them forward to the server so the web
client can use them first.

The web client installed as an app (on a phone's Home Screen, a
computer's dock) that keeps converted copies inside itself and plays them
with no server: on a flight, on a train, in a cabin with no signal. A
download is asked for on any device and collected by the one it's for: a
season chosen on the laptop at lunch is on the phone by the evening.

Contents: [The direction](#the-direction) · [What it changes](#what-it-changes) ·
[The installed app](#the-installed-app) · [The download
queue](#the-download-queue) · [Converting](#converting) ·
[Collecting](#collecting) · [Clearing up](#clearing-up) · [Playing
offline](#playing-offline) · [Sizes and formats](#sizes-and-formats) ·
[What the household sees](#what-the-household-sees) · [What browsers
allow](#what-browsers-allow) · [Security](#security) · [What stays as it
is](#what-stays-as-it-is) · [Order to build it](#order-to-build-it) ·
[Testing](#testing) · [Open questions](#open-questions)

## The direction

Discussed with the owner:

- **An app that opens offline.** A service worker keeps the web client's
  own files, so the installed app opens with no server and shows its
  Downloads. It isn't an offline copy of the library: browsing, search
  and streaming still need the server.
- **Converted copies only.** A download is the converted-download MP4
  (H.264, stereo AAC, HDR mapped to SDR) at a size from the ladder, never
  the original: browsers often can't play an MKV or HEVC, and an original
  is rarely the size a phone wants.
- **Kept inside the app, never saved as a file.** Downloads live in the
  browser's private storage for the site (the Origin Private File
  System), which the person reaches only through Bosh. Nothing lands in
  the device's Downloads folder or Files app.
- **A queue on the server.** A download is a record on the server, made
  on any device for a target device. The device collects it when it next
  opens or comes back online.
- **Shared files.** Downloads of the same copy at the same size with the
  same tracks share one converted file, counted by who still needs it.
- **Secure addresses only.** Offline use needs HTTPS (or `localhost`).
  At a plain `http://` address the Download control isn't shown at all.
- **Before phase 6 or with it** is the owner's choice
  ([Open questions](#open-questions)). Either way the native apps would
  use the same queue later.

## What it changes

Taken on, these change with it, in the pull requests that build it
(not now: this is a proposal):

- **AGENTS.md's rule** "No download buttons anywhere in the web client"
  becomes "No buttons that save files to the device": a copy kept inside
  the app for offline play is allowed; a file handed to the device is
  not.
- **web.md's shape**: "No downloads" and "no offline use" are replaced by
  offline downloads as here, and a Downloads page is added
  ([web.md](../web.md#shape)).
- **playback.md's converted downloads** move from "From phase 6, in the
  native apps" to the server as it is now, for the web client first. What
  they make, how they're scheduled and their limits stay as written, with
  these changes:
  - a download names the device it's for, and devices check in for
    theirs (new routes under `/devices/…`; [The download
    queue](#the-download-queue));
  - downloads alike share one file ([Converting](#converting));
  - text subtitles come as WebVTT beside the file rather than as a track
    in it ([Sizes and formats](#sizes-and-formats));
  - the 7 days a file is kept become a grace period, after which its
    downloads wait for their device rather than ending
    ([Clearing up](#clearing-up));
  - the 50 GB for everyone becomes a budget for `conversions/` that
    evicts rather than answering `limit_reached`; the 20 per profile
    stays, counting what's waiting or kept on the server, not what's on
    a device.
- **ops.md** follows: the data folder's `conversions/` line and Clean-up's
  "go 7 days after they're ready" say what [Clearing up](#clearing-up)
  says ([ops.md](../ops.md#clean-up)).
- **accounts.md's Downloads limit** keeps its meaning (as they are or
  converted smaller, off by default for members); in the web client it
  allows converted ones only.
- **notifications.md's `download_ready`** is no longer only for the
  native apps.

## The installed app

- **The service worker** keeps the client's built files (the page, its
  scripts and styles, fonts, icons) for the build it came with, and
  answers for them when the server doesn't. API requests, streams and
  pictures go to the network as before; it keeps none of them. The kept
  screens ([web.md](../web.md#kept-screens)) stay as they are, in local
  storage.
- **Opening offline**: when the page can't be had from Bosh itself, the
  app opens on its Downloads page for the profile
  last in use in this browser, showing what's on the device. When the
  server answers again, the app goes on as usual, and the Downloads page
  says so in one line rather than moving the person off it. "Can't be
  had from Bosh" is no answer at all, a `5xx` (a reverse proxy's 502
  with Bosh down), a redirect to another address (a captive portal on a
  train's Wi-Fi), or an answer that isn't Bosh's own page; the
  service worker asks with a short time limit, so a weak signal doesn't
  hold the app on a blank screen.
- **Updates**: a new build is fetched in the background when the server
  answers, and used from the next opening, never swapped under a page in
  use. A build the server no longer serves is still kept, so the app
  opens offline whatever version the server moved to meanwhile. The
  server's API versions ([api.md](../api.md#versions)) cover an old build
  talking to a newer server once it's back.
- **Where it's registered**: only in a secure context (HTTPS, or
  `localhost`). Over plain HTTP the web client registers nothing and
  works as it does today.
- **The manifest** (`web/public/manifest.webmanifest`) is there already;
  it gains the Downloads page as a shortcut.
- **The Content Security Policy** already allows `blob:` media
  ([web.md](../web.md#security)); the service worker comes from the
  server itself, as scripts do.

## The download queue

A download is a server record, per profile:

| Field | What |
|---|---|
| Who | The account and profile that asked |
| For | A device of the account's that this profile uses, or "any of my devices" |
| What | A copy (or a work, which takes the copy playback would choose), its size, audio track, subtitle choice |
| File | The converted file it shares ([Converting](#converting)) |
| State | `queued`, `converting`, `ready`, `collecting`, `on_device`, `expired`; `waiting` for its device; or `failed`, with why |
| When | Asked, ready, collected, last seen on the device, expires |

- **States**: `queued` until its conversion starts, `converting` while it
  runs (with progress), `ready` once the file is in `conversions/`,
  `collecting` while a device fetches it (from its first chunk until it
  reports the file whole or stops for a day), `on_device` once the device says it has the whole file and checked it,
  `expired` when the device has let it go or its time on the device ran
  out. A download whose file already exists skips straight to `ready`.
  `waiting` is a download whose file went before its device collected
  it ([Clearing up](#clearing-up)): it isn't converted again until its
  device (or, for "any of my devices", one of them) checks in, and then
  goes back to `queued`.
  `failed` says why: the conversion failed, the copy went, or the profile
  may no longer see the work or download.
- **Devices** are the devices playback already knows
  (`/api/v1/devices/{id}`), each a browser (or, later, a native app) with
  a name the person sees ("iPhone, Safari"). A device can keep downloads
  when it says so: the web client on a secure address with its service
  worker running, and, on iPhone and iPad, opened from the Home Screen
  ([What browsers allow](#what-browsers-allow)). Only those are offered
  as targets.
- **A chosen device by default**: Download, on a device that can keep
  downloads, is for that device; on one that can't (a TV, a desktop
  browser the person doesn't use offline), it asks which, with one line
  saying why this one can't: on iPhone and iPad in Safari, that Bosh
  needs adding to the Home Screen to keep downloads. "Any of my
  devices" is the other choice: the first of the profile's devices to
  check in collects it, and the others don't.
- **Seasons and playlists** are asked for at once, as one download per
  episode, as converted downloads already are.
- **API**, under the existing family (`/conversions/…`,
  [api.md](../api.md#route-families)):
  - `POST /api/v1/conversions` gains `device` (an id, or `any`);
  - `GET /api/v1/conversions` lists the profile's downloads with their
    state and progress;
  - `DELETE` one cancels it, or, once on a device, asks that device to
    remove it at its next check-in;
  - `GET /api/v1/devices/{id}/downloads` is a device's check-in: what's
    ready for it, what it should keep, renew or remove;
  - `PUT /api/v1/devices/{id}/downloads/{download}` reports a download
    collected, removed or expired on the device.
  - `conversion_changed` on the event stream, as written, also when a
    download moves to or from a device.
- **Limits** as converted downloads' are: each profile up to 20 waiting
  or kept on the server at once (`on_device` ones don't count: they
  hold nothing there, so a 22-episode season can live on a phone), and
  new ones wait below the
  data folder's disk-space warning ([ops.md](../ops.md#disk-space)).
- **Access** is checked when it's asked for, at each check-in and when
  each part of the file is fetched: a profile that can no longer see the
  work, or may no longer download, gets `not_found`, and its device is
  told to remove the copy ([Clearing up](#clearing-up)).

## Converting

The converted-download jobs as written
([playback.md](../playback.md#converted-downloads)), unchanged:

- Each is a job holding a video conversion slot. The first a person asks
  for, of what they asked at once, is in the Waiting class; the rest are
  Upkeep ([overview.md](../overview.md#work-and-the-scheduler)), so a
  season doesn't crowd out what someone sits waiting for.
- People take turns, one each in turn, oldest asked first; one download
  conversion runs at a time by default (Settings → Playback).
- Playback comes first: a conversion stops at a checkpoint when a stream
  needs its slot, and goes on from there.
- The transcoder can be on another computer: it makes the file in its
  work folder and the server takes it, over HTTP, into `conversions/`
  ([ops.md](../ops.md#the-data-folder)).
- Copies on paired servers are converted there where the pairing has
  `transcode`, else not offered; copies at an address, and copies on
  other media servers if that's taken on, aren't offered.

What's new is sharing:

- **One file per kind of download**: the file is known by the copy, the
  size, the audio track and any subtitle burned in (a picture subtitle).
  A second download of the same, for any profile or device, takes the
  existing file, or waits on the conversion already queued for it,
  raised to the higher class of the two.
- **Text subtitles beside, not in**: a text subtitle is a WebVTT file
  next to the MP4, so the subtitle chosen doesn't make a second
  conversion. The device fetches the WebVTT files for the languages the
  person chose (small, made from the copy's subtitles as streaming makes
  them).
- **Counted**: a file is kept while some download that uses it isn't yet
  `on_device` or ended. Its last such download collected or ended, the
  file goes ([Clearing up](#clearing-up)).
- **Access isn't shared**: a file is only ever reached through a
  download the asker's profile may see, so sharing a file never lets one
  profile reach another's copy.

## Collecting

- **Checking in**: when the app opens, comes back online
  (`online` event, or the server answering again), or is shown after
  being hidden, it asks its check-in (`GET /api/v1/devices/{id}/downloads`)
  and starts collecting what's `ready` for it, oldest asked first, one at
  a time.
- **In chunks**: each file is fetched in `Range` requests (8 MiB each, a
  setting of the client's) at a keyed address
  ([api.md](../api.md#media-addresses)), as converted downloads' are: 24
  hours, renewed by the check-in. Each chunk is written to the private
  storage as it comes, so a dropped connection, a closed app or a lost
  signal resumes from the last whole chunk, not the start.
- **Checked**: the check-in gives the file's size and a hash of each
  chunk. The device checks each chunk as it's written (the browser's
  digest takes a chunk at a time, never the whole file in memory) and
  the size at the end before reporting it `on_device`; a chunk that
  doesn't match is fetched again, up to three times, then the download
  is reported `failed`.
- **Background Fetch** where the browser has it (Chromium: Chrome and
  Edge, on computers and Android): the service worker hands the rest of
  the file to the browser, which carries on with the app closed and shows
  its own progress; the service worker moves what arrives into the
  private storage when it's done. The browser holds what it fetched in
  the site's storage until then, so for a moment the file takes twice
  its room: Background Fetch is used only when there's room for that,
  else the file comes in the foreground. Its address is made to last
  the fetch's expected time plus a day; one that expires partway leaves
  what arrived, and the app resumes from there in the foreground at the
  next check-in. Elsewhere, and on iPhone and iPad, files come only
  while the app is open.
- **Storage first**: before fetching, the device compares the file's size
  with what the browser says it has free (`navigator.storage.estimate()`)
  and, short of room, waits and says so on the Downloads page rather than
  failing partway. It asks the browser to keep its storage
  (`navigator.storage.persist()`), so the browser doesn't clear it to
  make room for other sites; where the browser declines, the Downloads
  page says downloads may be removed when the device is short of space.
- **Never a saved file**: chunks go to the private storage only. No
  `download` link, no `showSaveFilePicker`, no file handed to the
  system.

## Clearing up

On the server:

- **Collected**: a file goes once every download that uses it is
  `on_device` or ended. A file shared by a phone and a tablet stays until
  both have it.
- **Grace**: a `ready` file nobody has collected goes 7 days after it's
  ready, as converted downloads' do now ([ops.md](../ops.md#clean-up)),
  and its downloads become `waiting`, made again only when their device
  next checks in. So a phone left in a drawer doesn't hold a file for ever,
  and still gets it once it's back.
- **A budget for `conversions/`**: the 50 GB "all of them together"
  becomes a disk budget for the folder, in Settings → Playback beside the
  other conversion settings. A conversion that would go past it first
  evicts the oldest `ready` file no device is collecting, its downloads
  `waiting` as above. A file being collected is never evicted, and a
  `waiting` download is made again only when its device is online to
  collect it, so two devices don't evict each other's files in turn. A
  conversion that can't fit even then waits. Below the data folder's
  disk-space thresholds, `conversions/` does as written: new ones wait,
  and below 1 GB those running stop.
- **Ended records**: a download `expired` or `failed` is listed on the
  Downloads page for 30 days, then removed. Nothing about it is in
  backups.

On the device:

- **Expiry**: a download on the device expires after 30 days without a
  check-in (a setting, Settings → Playback, for the server's devices
  together), and each check-in renews it. The Downloads page shows when
  one expires once it's within 3 days. An expired download stays in the
  list, can't be played, and goes as soon as the device is online, or at
  once if the person removes it.
- **Told to remove**: a check-in that says the profile may no longer see
  the work, or may no longer download, or that the person removed it on
  another device, removes it on the device.
- **Removed by the person**: on the Downloads page, one at a time, a
  season at once, or all; reported at the next check-in.
- **Removed by the browser**: if the browser cleared the site's storage
  (see [What browsers allow](#what-browsers-allow)), the next check-in
  finds the device missing what the server thinks it has, and reports
  those `expired`, so the person sees what went and can ask again.
- **Signing out** in the app sends what was watched offline first when
  the server answers, then removes this account's downloads from the
  browser, saying how many first, and if anything watched offline is
  still unsent, saying that too.
- **A session ended by someone** (signed out elsewhere, "Sign out
  everywhere", the account removed or disabled) removes the downloads
  at the next contact with the server, which says the session was ended
  rather than run out. Progress still unsent is kept until that profile
  signs in again in this browser, then sent, and dropped if another
  account signs in.
- **A session run out** (30 days unused,
  [accounts.md](../accounts.md#sessions), as after a long trip) removes
  nothing: the downloads stay playable to their own expiry, and the
  progress is sent once the person signs in again.

## Playing offline

- **The player** plays the stored MP4 from the private storage (a `File`
  from the Origin Private File System, as a `blob:` address), with
  seeking, as a direct play. No session, no decision, no stream from the
  server. The same player, with what doesn't work offline (quality,
  casting, versions, watching together) hidden.
- **Subtitles**: the WebVTT files stored beside it, as the player's text
  tracks, styled as streaming's are.
- **Kept with each download** at collection: the title, its artwork at
  the sizes the Downloads page shows, the episode's and show's names,
  the duration, the chapters and markers (so Skip intro and Next episode
  work offline, the next being the next download of the show on the
  device), and the profile's resume point then.
- **Progress offline**: kept on the device (IndexedDB) with when it was
  watched, and sent when the server answers again: each as a progress
  report with its time, and each play that passed watched as a play in
  history, on that device. The server keeps the newer of what it holds
  and what's sent, by when it was watched rather than when it arrived, so
  an evening offline on the phone doesn't undo what was watched on the TV
  meanwhile. Watched follows the catalog's rules (90 %, or past the
  credits marker; [catalog.md](../catalog.md#peoples-data)).
- **One profile**: offline, only the downloads of the profile last in use
  in this browser are shown, with no profile switching. PINs and limits
  are checked by the server, so the device can't check them; showing
  only that profile's keeps what it shows to what that profile already
  had. Another profile's downloads on the same device stay stored and
  show once online and switched to.

## Sizes and formats

- **What the device reports**: its screen in real pixels (CSS pixels
  times `devicePixelRatio`), whether it decodes each size of H.264 MP4
  smoothly (the Media Capabilities API, `decodingInfo` with type `file`),
  and its free storage (`navigator.storage.estimate()`). Sent with the
  device's profile ([playback.md](../playback.md#device-profiles)).
- **The size suggested** is the largest on the ladder (1080p, 720p,
  540p, 360p; never bigger than the copy) that fits the screen's long
  side and decodes smoothly, one step smaller where the device has room
  for fewer than five such files. The person can choose another; the
  size of each is shown, estimated from its bitrate and the copy's
  duration.
- **The ladder only**, so downloads alike share a file. No size of its
  own per device.
- **H.264 MP4 with stereo AAC for now**, as converted downloads are:
  every browser plays it. HDR is always mapped to SDR. A picture subtitle
  is burned in; a text one is WebVTT beside.
- **HEVC or AV1 later**, as a choice per device where the device decodes
  it and the server's hardware encodes it, for files about half the
  size. A file in another codec is another conversion, and shares only
  with devices that chose the same, so it costs a second conversion when
  a household's devices differ. Not part of this proposal's first build.

## What the household sees

Design-first: the mockup (`mockups/web`) and DESIGN.md get these before
the client does, with impeccable's critique on each. In outline:

- **Download** on a title's page, a season and an episode, beside Play,
  where the profile's limits allow downloads and conversion, the copy is
  offered, and the browser is on a secure address. Choosing it offers
  the size (the suggestion chosen), the device (this one, when it can
  keep downloads), and the audio and subtitles (the profile's usual
  choices). Its state shows in place: queued, converting with progress,
  collecting with progress, on this device.
- **Downloads**, a page of its own, in the user menu and, when the app is
  open offline, as the whole app:
  - on this device, playable offline, by show and season, with each
    one's size and when it expires once that's near;
  - coming to this device: queued, converting, being collected, waiting
    for room;
  - for other devices, asked from here;
  - the storage Bosh uses on this device and what the browser says is
    free.
- **Offline**: the Downloads page alone, with a quiet line that the
  server can't be reached. Nothing else in the navigation.
- **Administrators**: downloads converting show in Activity, as
  converted downloads already do; `conversions/` shows in Settings →
  Server → Storage with the budget.

## What browsers allow

Hard limits, said plainly in the spec and, where they apply, in one line
in the interface:

- **A secure address**: service workers and the Origin Private File
  System need a secure context. A server reached at a plain `http://`
  address on the local network gets no offline mode, and the Download
  control isn't shown there. HTTPS comes from the server's own
  certificate, a reverse proxy or Tailscale Serve
  ([ops.md](../ops.md#ports)).
- **One address, one store**: each origin keeps its own storage. Downloads
  made at the home address aren't there at a remote address (or the away
  relay's, if that's taken on), and the other way round. A household that
  uses both installs the app from the address it uses away, where
  downloads matter.
- **iPhone and iPad**: no Background Fetch, so files come only while the
  app is open. Safari clears the storage of a site left unused for a
  while, unless the app was added to the Home Screen; so on iPhone and
  iPad a device keeps downloads only in the Home Screen app; in Safari,
  Download asks for another device, saying Bosh needs adding to the Home
  Screen to keep them on this one.
- **Storage quotas**: each browser gives a site a share of the device's
  space, which differs by browser and has changed between versions, and
  may clear a site's storage when the device runs short unless the site
  was granted persistent storage. Bosh reads what it has rather than
  assuming a figure.
- **Installing** differs: Chromium browsers install on computers and
  Android, Safari adds to the Dock and the Home Screen, and Firefox has
  only lately begun to on some systems. A browser that doesn't install
  can still keep downloads in a tab on a secure address, without the
  app's icon; it opens offline only where its service worker answers
  for the tab.

## Security

- **As private as the device**: a download is the converted video in the
  browser's storage for the site. It isn't encrypted beyond what the
  device does, and anyone using that browser profile can reach it. The
  Download dialog says nothing more than the size; the risk is the same
  as any app's downloads.
- **Keyed addresses** for every chunk, each for one download of one
  profile, expiring, renewed by check-in; access checked again at each
  fetch ([The download queue](#the-download-queue)).
- **No token in storage**: the service worker and check-in use the
  session cookie, as the web client does now
  ([web.md](../web.md#security)). Offline, nothing is signed in: the app
  plays what's stored and sends nothing.
- **Offline progress is checked** when it arrives: a report for a work
  the profile can no longer see is dropped; one with a time ahead of the
  server's clock is taken as now.
- **The service worker's scope** is the web client's own (`/`), and it
  never answers for the API, streams or the Jellyfin-compatible API, so
  it can't serve a stale answer for something that should be checked.

## What stays as it is

- **Jellyfin's apps** keep `/Items/{id}/Download`: the original as it is,
  for Swiftfin and Findroid ([playback.md](../playback.md#downloads)).
  They don't use the queue.
- **The native apps of phase 6** would use the same queue and the same
  files, a device of their own kind, with their own player and storage,
  and Background Fetch's place taken by the system's background
  transfers.
- **Automatic downloads** ("keep the next three episodes of what I'm
  watching on my phone") are a later step: a rule per device that queues
  downloads at check-in. Not part of this.
- **Streaming** is unchanged. A work with a download on the device still
  streams when the server answers; the download is for when it doesn't.

## Order to build it

Three batches, each its own pull request:

1. **The service worker and opening offline**: the client's files kept,
   opening with no server on a page that says so (an empty Downloads
   page until batch 3), updates from the next opening, nothing on plain
   HTTP. Small, and useful only with the rest.
2. **Converted downloads and the queue, on the server**: brought forward
   from phase 6 as [Converting](#converting) and [The download
   queue](#the-download-queue) say, with sharing, the budget and the
   check-in; tested through the API alone.
3. **The web client's downloads**: Download, the Downloads page, storage
   use, collecting, playing offline and sending progress back. Visible,
   so design-first: a mockup and DESIGN.md first, approved by the owner,
   then the client.

## Testing

- **In CI**: the queue's states end to end against a real server with
  the fixture library: two profiles asking for the same episode at the
  same size share one file and one conversion; the file goes once both
  are collected; one left uncollected goes after the grace period and
  its download goes back to `queued`; the budget evicts the oldest
  uncollected first. Access: a profile that loses the work or the
  Downloads limit gets `not_found` on the next chunk and a removal at
  check-in.
- **In the browser** (Playwright, Chrome and WebKit, on HTTPS): download
  an episode, cut the network midway and resume from the last chunk; go
  offline and open the app to its Downloads page; play with seeking and
  subtitles; watch past 90 % offline, reconnect, and see it watched with
  the newer of two progress reports kept.
- **Plain HTTP**: no service worker registered, no Download control.
- **By hand**: CLI-22 and CLI-23 ([hand-checks.md](../hand-checks.md#clients))
  decide what iPhones and Android phones really allow, so they run before
  batch 3, not after.

## Open questions

Each for the owner, with a recommendation. Decided before this is taken
on.

- **AGENTS.md's rule.** Recommended: reword it to "No buttons that save
  files to the device", which still keeps files out of the device's
  Downloads folder while allowing offline copies kept inside the app.
- **Converted copies only, not originals.** Recommended: converted only.
  Browsers often can't play MKV or HEVC, an original is rarely a size a
  phone wants, and Jellyfin's apps already give originals to those who
  want them.
- **No Download control on insecure addresses.** Recommended: not shown
  at all at a plain `http://` address, rather than shown and explained,
  so the household on the local network sees nothing that doesn't work.
  Queueing for a phone from a laptop on plain HTTP waits for the laptop
  to use HTTPS too.
- **The device by default.** Recommended: this device, or a chosen one,
  rather than "any of my devices", so a download lands where the person
  expects it; "any of my devices" stays a choice.
- **Timing.** Before version 1, or with phase 6. Recommended: before
  version 1, after the batches already in #426: batches 1 and 2 are work
  the native apps need anyway, and the web client is what most of the
  household uses on a phone until then.
- **Expiry on the device.** Recommended: 30 days without a check-in,
  renewed at each, so a long trip doesn't lose what's on the phone, and a
  device not seen in a month doesn't keep what the profile may no longer
  see.
- **A PIN offline.** Offline, the profile last in use shows its downloads
  with no PIN asked, since the server can't check one. Recommended: keep
  it so (the downloads are that profile's, on that profile's device), and
  say in Account that a profile with a PIN may want its downloads on a
  device of its own.
