# Casting

Status: **draft**. Expect changes. Built so far, in `crates/cast` (from
Pley at commit 63a0e7d90): finding Google Cast and AirPlay devices by mDNS
and by address, their models and profiles, casting a movie, episode, home
video or extra as the caster's profile with the session followed by asking
the device, subtitles, AirPlay pairing, the [Network](#network) checks and
the [Security](#security) rules; each device listed as a target of the
device menu (`targets::Target`, [api.md](api.md#remote-control)), taking
its commands over the remote socket; the routes `/api/v1/cast…`
(devices, casting, PINs and pairing, and the subtitled playlists AirPlay
devices fetch by key) and, for administrators, `/api/v1/network/…` with
Settings → Network's casting part; in the web client, the device menu's
cast devices and the PIN asked for where Play needs one; and Live TV
channels ([Live TV](#live-tv)). The server lists eligible TVs for
[saved device groups](playback.md#saved-device-groups) and can play
on-demand video on several Apple TVs together over AirPlay (experimental). Not yet: DLNA TVs, music, shows and seasons (Next Up), the end after 45
seconds of nothing fetched (a channel's has it), commands sent while a
cast loads, tracks and next from the menu (a channel's up and down have
them), and the setup's question.
Meets CAST-1 to CAST-7 in the [overview](overview.md#casting-cast). Starts
from Pley's casting (its `cast` and `airplay` modules and the Casting part
of its API doc), which is brought over; DLNA TVs are new, and under
consideration ([PLAN.md](../PLAN.md#under-consideration)).

Playing something on a TV or another device from the web client: on Google
Cast devices (Chromecast, Google TV, TVs with Cast built in), on AirPlay
devices (Apple TV, TVs with AirPlay 2, Macs), on DLNA TVs (most Samsung,
LG, Sony and Panasonic TVs, which have no app until the native ones), and
on the server's own players open elsewhere. The **server** is the sender: it finds the devices, hands
them the stream and controls them, so casting works from any browser (Chrome
has no AirPlay, Safari no Cast) and on devices the browser can't see.

Contents: [Targets](#targets) · [Finding devices](#finding-devices) ·
[Who may cast](#who-may-cast) · [Casting a title](#casting-a-title) ·
[What each device plays](#what-each-device-plays) ·
[Subtitles](#subtitles) · [AirPlay pairing](#airplay-pairing) ·
[DLNA TVs](#dlna-tvs) · [The cast session](#the-cast-session) ·
[Live TV](#live-tv) · [Copies on other servers](#copies-on-other-servers) ·
[Casting from Jellyfin's apps](#casting-from-jellyfins-apps) ·
[Network](#network) · [Security](#security) ·
[TVs browsing the server (later)](#tvs-browsing-the-server-later) ·
[Open questions](#open-questions)

## Targets

| Target | Found by | Plays |
|---|---|---|
| **Google Cast device** | mDNS (`_googlecast._tcp`), or added by address | Movies, episodes, home videos, music, Live TV channels |
| **AirPlay device** | mDNS (`_airplay._tcp`), or added by address | The same |
| **DLNA TV** (a UPnP media renderer), under consideration | SSDP (`urn:schemas-upnp-org:device:MediaRenderer:1`), or added by address | Movies, episodes, home videos, Live TV channels; music with the music phase |
| **The server's own player** elsewhere | Its remote connection ([api.md](api.md#remote-control)), open as a player | The same, as that player's own Play would |

- A TV with both Google Cast and AirPlay is listed once, as a Cast device;
  a TV with either and DLNA too, once, as the Cast or AirPlay device, which
  is better controlled.
- A Cast or AirPlay device where one of the server's own players is open
  (a native app on that TV, later) is listed once, as that player, which
  plays better than the device's built-in player.
- AirPlay speakers and receivers too old to pair as HomeKit does aren't
  listed for video. Music to AirPlay and Cast speakers, and to speaker
  groups, comes with the music phase.
- The computer the server runs on isn't listed.
- The server lets an account save [device groups](playback.md#saved-device-groups)
  of Apple TVs over AirPlay and Bosh web players. Only a home account
  sees the TVs, while casting is on and devices can reach the server.
  Each TV must be paired or open to be added. Saving sends no commands.
  For [synchronized sessions](api.md#synchronized-sessions) only Apple
  TVs that play video offer timing support. The server checks the
  selection and saved version before sending any command. A TV that
  still needs a PIN must pair through ordinary casting first.
- An Apple TV in a session plays as the profile that added it, with
  its own model, stream key and subtitle playlist. The server checks
  permission and pairing again for each title. If the TV is waking,
  the server retries the connection twice before giving up. It never
  retries a refused pairing as an open device or starts a separate cast
  when a TV fails to join. A refused stream can retry with the basic
  AirPlay profile under the same ticket. See [household playback](playback.md#household-playback-on-apple-tvs-and-browsers)
  for how the server checks timing.
- A participating TV takes transport commands for the session from
  the account playing there. The TV keeps its own sound settings.
  A different home account can stop that TV alone. It has no access
  to the group's controls, queue or list of players. When another
  cast takes the TV, the rest of the group continues. A cast still
  starting does not take the controls from the one on screen.
  Losing home access leaves playback running but stops that account
  controlling the group while a TV is in it. Its browsers can leave.

## Finding devices

- The server looks by mDNS, and by an SSDP search for DLNA TVs, on its own
  network when someone opens the cast menu and its last look is over 30
  seconds old, and keeps a device that stops answering for 5 minutes. It
  sends SSDP searches and reads their answers; it doesn't listen on SSDP's
  port, so it answers no one's searches.
- It tells models apart by their mDNS records and, for Cast devices, the
  device's local setup API (port 8008), asked once per device; for DLNA
  TVs, by the device description the SSDP answer points to (maker, model)
  and the formats its `ConnectionManager` lists. The model decides what the
  device plays ([below](#what-each-device-plays)).
- **Added by address**: an administrator can add a device by its IP address,
  for networks mDNS and SSDP don't cross (VLANs).
  The server checks it is a Cast, AirPlay or DLNA device and keeps it.
  A look that finds it at a new address (its DHCP lease changed) keeps it
  there: Settings → Network shows the new address, and it's where the
  server tries after a restart.
- **On or off**: casting to devices is a setting (Settings → Network). Off
  by default; the first-run setup asks whether to turn it on, explaining
  that the server will look for TVs on the network. While off, the server
  doesn't look and lists none. The server's own players are always offered.

## Who may cast

- Devices on the network are the household's: any profile of an account the
  administrator marks as **home** may cast to them, from wherever it is.
  Accounts of friends elsewhere aren't home and see no devices, even while
  on the server's network; a visiting friend casts once their account is
  marked home. Where a request comes from never decides it, since proxies,
  VPNs and Docker make that easy to get wrong. The owner's account is
  always home, and a disabled account never counts. Marking an account
  home, or no longer, and handing the server over change who reaches the
  devices at once; what an account already cast plays on.
- **Disabling or deleting an account** stops what it cast at once, on every
  device, as its own Stop would: a title, a channel or a cast still
  starting, and the device's player closes. Deleting a profile stops that
  profile's. What others cast there plays on.
- In version 1, casting is from the web client. The native apps, later,
  cast the same way with the `remote` scope.
- A cast plays as the **caster's profile**: its limits, its progress, its
  watch state. The device has no profile of its own.
- **What a device plays is shown only to who may see it**: a household
  profile sees the work, its title and its place on a device only if it
  could see the work itself, by the catalog's access rules and its own
  limits. Any other household profile sees only the device's name and
  that something plays (no title, poster, work or place), in the device
  menu, its state over the remote socket and everywhere else a cast's
  state reaches a client; it may still pause, resume or stop it, as the
  household's, but not move it or change its volume, which the device's
  listing doesn't offer it either (its `can` leaves out `seek` and
  `volume` while what plays isn't that profile's to see). A profile can't cast what it can't see.
- What's sent to one of the server's own players plays there as its own Play
  would: its pause, seek and place stay that player's, whether pressed there
  or sent from a remote. A browser can also watch a [group channel](#live-tv).
- The server's own players are listed to profiles of the same account
  only; casting to another account's player is never offered. Casting to a
  player on another profile of the same account switches it to the
  caster's profile only by [Switching profile](accounts.md#switching-profile)'s
  rules (the caster's PIN where the caster's profile has one and can see
  more), so a child's TV never becomes a PIN-protected profile's without
  that PIN.

## Casting a title

`POST /api/v1/cast` with the target (by its id in the device list or as a
target), and one of a work (movie, episode,
home video, track, album, artist, playlist, show or season), or a channel:

- **Where it starts**: the person's resume point, or `start` in
  milliseconds; a show or season starts at Next Up; an album, artist or
  playlist plays in order, or shuffled.
- **Tracks**: the audio and subtitles the person picked on the work's page,
  else their saved choices.
- **Which copy and how it plays** is playback's decision
  ([playback.md](playback.md)), with the device's profile from its model
  and the network between server and device.
- The answer comes once the device plays (up to 3 minutes; a cast not
  playing by then is stopped and answers `cast_failed`), with the session's
  id. The web client shows progress meanwhile.
- A list shuffled, or in another order than its own, whose first title the
  device plays already for the same profile isn't a new cast: the title
  plays on, and only what follows it changes
  ([playback.md](playback.md#the-queue)).
- A new cast to a device ends the one before once the new one plays; one
  that fails leaves the old playing, its Up next as it was. The same title
  cast again to the device playing it, by the same profile, is the same play
  in History ([ops.md](ops.md#history-and-the-dashboards-numbers)), with what
  the old one played while the new one got ready; a try that fails gives the play
  back to the old one, and one sent again before the last played takes it
  over. A cast that ends while the new one gets ready writes the play's end
  itself; the new one carries it on only once it plays. So does one ended
  as the new one starts because the server has no room for both (one video
  conversion at a time).
- A new cast the server has no conversion left for, by its limits
  ([playback.md](playback.md#the-transcoder)), ends the device's old one first,
  whichever profile cast it, if that makes room. The device stops then, and
  the old cast isn't put back should the new one not play.
- What moves to the device from another of the profile's players, named by its
  session (`queue_from`), plays on there until the device plays it, and that
  player ends it then. Where a limit (the profile's streams, or the server's
  conversions) has no room for both, that session ends first, at the place the
  cast starts from; so does the device's old cast where the limit needs both
  gone. No other playback ends for a cast.
- Stop, from the caster's profile, gives up a cast still starting on the
  device, from the moment it's asked for, and stops what the profile plays
  there meanwhile. The cast answers `cast_failed` with `reason` `stopped`,
  over the remote socket too, so no remote of the profile's calls it a
  failure. The device's player is closed if it was opened for the cast,
  also where it opens only after Stop. Another profile's cast, starting or
  playing there, is left alone: where one starts as this one stops, the
  player they may share stays open for it.
- A caller may name its cast, with an `id` of its own making, and give up that
  one alone (`DELETE /cast/{id}`): a Stop says only which device, so one that
  gets there before the cast it's for would stop what played there. A cast
  given up first is refused when it comes (within 5 minutes), one starting
  goes as by Stop, and one that plays stops. What else plays or starts on the
  device is left alone, the profile's own too, but for a channel's: the one
  it's to take the place of stops with it.

Errors, in the API's shape ([api.md](api.md#errors)): `not_found` for a
device the server can't find or a work the profile can't see;
`not_castable` (422) for what the target doesn't play; `pairing_needed`
(409) for an AirPlay device that wants a PIN; `cast_unreachable` (503) when
the server listens on no address the device can reach ([Network](#network));
`cast_failed` (503), whose message is the reason alone, for the client to
say after its own "Can't play on Kitchen TV:".

## What each device plays

Cast and AirPlay devices don't say what they decode, so the server knows
them by model, as Pley does. Each model is a device profile for playback:

| Devices | Video | Audio | Stream |
|---|---|---|---|
| Every Google Cast device | H.264 up to 1080p | Stereo AAC | MP4, or HLS of MPEG-TS |
| Chromecast Ultra, Chromecast with Google TV (4K), Google TV Streamer | HEVC, up to 4K, HDR10 | AAC, AC-3, E-AC-3 where the TV takes them | HLS of fMP4 |
| Chromecast with Google TV (HD) | HEVC up to 1080p | AAC | HLS of fMP4 |
| TVs with Google TV or Android TV built in | HEVC up to 4K, no HDR | AAC | HLS of fMP4 |
| Apple TV 4K | HEVC, up to 4K, HDR10, HLG, Dolby Vision where the stream keeps it | AAC, AC-3, E-AC-3 up to 5.1 | HLS |
| Apple TV HD | H.264 up to 1080p | AAC, AC-3, E-AC-3 | HLS of MPEG-TS |
| Other AirPlay receivers (TVs, Macs) | H.264 up to 1080p | Stereo AAC | HLS of MPEG-TS |
| Every DLNA TV | H.264 up to 1080p | Stereo AAC | One MPEG-TS stream over HTTP |
| DLNA TVs from Samsung, LG, Sony and Panasonic, by model where it's known | HEVC up to 4K where the model takes it; HDR10 only where a row says so | AAC, AC-3 | MP4 or MKV as it is, by range; else one MPEG-TS stream |

- Surround sound converted for a device goes as E-AC-3 5.1 where the row
  decodes or passes it through with more than two channels (Apple TVs, a
  Chromecast 4K), else as stereo AAC
  ([playback.md](playback.md#how-a-copy-plays)).
- A DLNA TV's list of formats only narrows its row: a format the row
  allows but the TV doesn't list isn't sent. The list alone never widens
  the basic row, since TVs list formats they can't play well.
- A device that refuses its stream gets a new one with its kind's basic
  profile, and its model keeps the basic profile until the server
  restarts.
- A copy the device's own profile has no stream for goes with the basic
  one, which its model doesn't keep: sound alone comes in MPEG-TS, which
  a Chromecast Ultra's row leaves out.
- The table lives in the `cast` crate as data, with a test per model, so a
  new model is a row.

## Subtitles

- **Google Cast**: text subtitles go beside the stream as WebVTT; picture
  subtitles are burned in.
- **AirPlay**: the player shows only subtitles the stream's playlist names,
  so a text track is put into the HLS playlist, which makes the cast a
  stream (copied where it can be, not converted); picture subtitles are
  burned in. When the server can't make a stream (the transcoder down, its
  limits reached), the file plays without subtitles, and the session says
  so.
- **DLNA TVs**: a text track goes beside the stream as SubRip where the
  model's row says the TV takes it (Samsung's `CaptionInfo.sec` header, and
  the UPnP `res` entry most others read); otherwise, and for picture
  subtitles, it is burned in.

## AirPlay pairing

- An AirPlay device may want a PIN. The cast answers `pairing_needed`,
  with the device's name as the cast menu lists it (`details.device`), for
  a client whose list of devices never came. The web client asks the
  server to have the device show one, the person types it, and the cast is
  sent again.
- The pairing is the server's, for every home profile's casts, and stays
  until an administrator forgets it or the device is unpaired or reset. Its
  keys are encrypted with `secret.key` ([ops.md](ops.md#keys)).
- A wrong PIN answers `wrong_pin` (422). Wrong PINs: 5 in 15 minutes per
  device, and 20 in 15 minutes per account whatever the device, then
  `too_many_requests`; a new PIN is shown at most every 3 seconds. A
  device's count goes only with time or once it's paired with, never to make
  room for another's: the accounts' limit is what keeps the counts few, so
  devices made up on the network neither clear a real one's count nor keep
  anyone else from pairing with it.
- A device open to everyone on its network needs no PIN.

## DLNA TVs

Under consideration ([PLAN.md](../PLAN.md#under-consideration)); the design
is in [considered/dlna.md](considered/dlna.md#casting-to-dlna-tvs). In
short: UPnP's `AVTransport` and `RenderingControl`, files served with
ranges or converted to one MPEG-TS stream, and the next episode sent by the
server. The rows and rules above that name DLNA apply once it's taken on.

## The cast session

A cast is a playback session like any other
([playback.md](playback.md)), of the caster's profile, on the device:

- **Controls**: play, pause, seek, skip, next and previous, tracks, stop,
  and volume on Google Cast devices (AirPlay devices keep volume to
  themselves). Commands sent while the cast loads are passed on once it
  plays.
- **Remote control**: the session appears to the account's remotes
  ([api.md](api.md#remote-control)), so another browser or device of the
  account can control what is casting.
- **Progress**: the server asks the device where it is every 5 seconds
  (`GetPositionInfo` on a DLNA TV) and
  keeps the place and watched state as any player's reports would, the last
  one too however the cast ends.
- **Ends** when the device stops or finishes, another app takes the device
  over (on a DLNA TV, its transport plays an address that isn't ours), someone stops it from a remote, or the device fetches nothing for
  45 seconds.
- **Limits**: a cast counts against the profile's streams and the server's
  conversions like any session; a new cast that would fit only with the
  device's old one ended ends it first ([above](#casting-a-title)).

## Live TV

A [live group](playback.md#live-tv-groups) uses the synchronized player
on eligible Apple TVs and Bosh browsers. The TV receives an
`insertPlayQueueItem` with a private HLS `Content-Location` and
`Start-Position` relative to the load's origin. At the origin, request
the first millisecond. Zero can make a TV start at its own live point.
Each replacement uses a new URL and origin. Read `playbackInfo` position
and rate, require `readyToPlay` and ignore duration as evidence of
readiness or completion. A TV can report an empty live buffer while
playing. Accept motion only after two consecutive intervals agree
with the requested speed. After playback starts, an advancing but
inconsistent reading with an empty buffer can wait up to 1.5 seconds
from the last confirmed motion. After missing replies at unchanged
speed, an advance consistent with the full gap can restart sampling.
It still takes two matching intervals to confirm playback. A stationary
playhead still signals a stall, even after a slow reply.
The in-memory receiver verifies the binary commands with this timing
model. In a [five-minute check](../bench-results/2026-12-31-live-airplay.md),
both TVs loaded the first segment. Starts later in a rolling playlist
remain a [hand check](hand-checks.md). A TV without usable
timing cannot establish alignment. TV sound stays on the device.
Check for another profile's cast or pending request before connecting
and again when registering the TV. Leave that playback alone. Show the
group in Now playing. A Stop addressed to one shared TV removes only
that TV, including during startup. During a channel change, check the
remaining selection again without the TV. A Stop addressed to the
session ends it for everyone.

The following rules describe a cast to one device.

- Casting a channel starts a viewer of the caller's, by Live TV's rules
  ([live.md](live.md#tuning)): it joins a tuner or takes a free connection,
  and never takes one over. With none free it answers `conflict` with the
  connections in use; the person can take one over from the web client's
  player and cast again, which the player's Take over does in one step.
- The device plays the live stream from its live edge, as H.264 and AAC,
  which every device takes. No pause or seek on the device; the pause
  buffer is the web client's.
- **Next and previous channel** are the server's: the channel after or
  before in the profile's channel list, in its order
  ([live.md](live.md#group-order)), round at the ends, cast as a
  new channel. The old viewer ends as the new one starts, freeing its
  connection. After a channel the device couldn't play (off air, refused, no
  connection free, one that can't be converted) they count from that one, so
  each press goes one further, past a run of them: from its card in the web
  client's remote, and for presses the same way in the remote and the cast
  menu's row, where the old channel plays on. A remote that only sends commands, such as a Jellyfin
  app, goes on past them too, as the server remembers the last one refused
  while the old channel plays on: until another plays, the other way is
  pressed, the profile no longer sees that channel, or the cast ends. One
  press tries one channel. Round to the one that plays, it plays on.
  Pressed again before the last press's channel plays, either way, it counts
  from that channel, which gives its connection up at once, so a run of
  presses never holds one each. A press turned away because the device had
  too many at once leaves the last one to play.
- **One change soon after another** on a device, to a channel or a title: the
  later one asked for plays. The earlier one, still starting, gives way to it,
  a channel its connection too, as does one given up. Only the same profile's
  on the same device: a connection someone else watches, or the profile
  watches elsewhere, is never taken.
- A connection taken back or taken over stops the device, and the caster's
  web client says why.
- A change of channel that doesn't start, where the old channel's one
  connection went to the new one, stops the device rather than leave it
  on a stream that no longer plays, and the caster's web client says so.
  The old channel isn't put back: its connection has gone, and a device
  that refused one channel is as likely to refuse it again. With a
  connection to spare the old channel never stopped, and plays on, unless
  the device let go of it for the new one.
- Where a device refuses what's cast over a channel, a channel or a title,
  it either plays the channel on, or has let it go and shows an empty
  player. Then the player closes, the channel's connection is let go, and
  the web client gives one reason, once. A title that plays when a channel
  is refused over it goes the same way.

As built (`crates/cast/src/channels.rs`; `POST /cast/channel` and
`POST /cast/channel/step`, the `cast_stopped` event):

- A cast is a live session of the caller's with the device as its client
  (Activity lists it, with Stop), under the profile's Live TV access,
  groups and limits: the streams limit counts it with the profile's other
  channels, and a profile not allowed conversion can't cast a feed that
  isn't H.264 and AAC. The device fetches the transcoder's HLS for the
  session by its stream key; it never gets a provider's address or
  credentials.
- `replaces` names the caller's own session the cast takes the place of
  (another profile's is ignored): its tuner counts as free to the cast,
  which joins it, and the old session ends once the device plays. Moving a
  channel from the web client to a device uses it, and channel up and down
  use the device's own cast, so a provider with one connection still
  changes channel. A change that can't start leaves the device on its
  channel, unless that one connection had to be let go for it, or the
  device dropped the channel.
- A profile's casts on one device are one viewer to Live TV
  ([live.md](live.md#tuning)), so its changes there follow the rule for
  changes on any device. What plays there still goes on until the new
  channel does. A title is numbered with them, and a channel asked for before
  it gives way as the title starts to be sent. An earlier change, or title,
  overtaken so answers `cast_failed`.
- `POST /cast/channel/step` takes `from`, the channel to count from, in
  place of the one the device plays: the web client sends the one that was
  off air, whether the device plays another, or nothing. Without it, or where
  the profile sees that one no longer, a step counts from the one playing;
  the remembered one, and the one still starting, are for the menu's Next and
  Previous commands, which can't say. A channel off air
  answers 503 `unavailable` with `details.reason` `offline`,
  `details.channel`, the channel it tried, and `details.stopped`, whether
  the device's own had to let its connection go for it. One the device
  doesn't play answers `cast_failed` with its `details.channel`, and one the
  transcoder can't make `unavailable` with the same, so the
  next press goes on from it, on that one's card.
- After a refusal the server asks a Google Cast device what its player
  holds, and closes it when that's nothing, or still loading what was
  refused. A session of AirPlay's that never played is ended on the device
  (`TEARDOWN`).
- `moves_from` names the devices the channel moves from, when it moves from
  one device to another. Once it plays, the channel the caller's profile
  had cast to each before the move stops there, or is given up if it was
  still starting. What the profile casts there since plays on, as do its
  films and other profiles' casts. A move that doesn't start leaves them as
  they were. Moved back to a device it hasn't stopped on, the channel plays
  on there in the same session, and the other device gives it up.
- A channel's address opened in the web client without `?on=` or `?here`
  waits for the devices to be listed (5 s at most, once a page) before
  it chooses: to the device Play goes to, or one that plays the channel
  already, else here.
- The streams limit doesn't count what the cast takes the place of: the
  session it replaces, a film cast to the same device, starting there or
  playing, and, at the limit, a channel on the devices it moves from, the
  same. It's counted again as the channel starts, in the count playback
  shares, so a film started meanwhile is counted too. At the limit,
  the same channel cast to another device moves: it stops once this plays,
  and `cast_stopped` tells its caster as `taken_over` by them (`by_you`),
  `taken_on` the device it moved to. A film cast at the limit takes the
  place of the device's channel as it does a film cast there before it:
  the channel's viewer ends as the film starts, its caster told nothing,
  the device being theirs to play the film on.
- `take_over` takes a connection and casts in one call, by the same rules
  as watching.
- The cast stops, and `cast_stopped` says why (to the caster's profile
  alone), when its connection is taken over (`by`, and `by_you` and
  `taken_on`, the device, for the caller's own doing elsewhere), taken for a
  recording (either with `taken_channel`, null for a channel the profile
  doesn't see), the channel goes
  off air, an administrator stops it, the profile is no longer allowed,
  or the device is lost: it says it ended, it stops answering, or nothing
  has fetched the stream for 45 seconds. A channel that ended for
  something else that didn't start, a channel or a title, is
  `change_failed` (with `changed_to`, null where another profile cast what
  the caster may not see), told once. `taken_back` is in the event for
  when paired servers share Live TV (phase 2); nothing sends it yet.
- Stop, from the caster's profile, gives up a channel still starting on the
  device as it does [a title](#casting-a-title): while it's tuned, while the
  device loads it, or as a change of channel, when what played there stops
  too. Its connection is let go (one still being tuned, once the feed
  answers), Activity no longer lists it, and `cast_stopped` says nothing.
  Another profile's cast is left alone, also when Stop is pressed again
  before the one given up has gone. A channel moving there stops on the
  devices it moves from too.
- Only the caster's profile sees the channel in the cast menu's targets,
  with the live session it plays as (`state.channel.session`), and only it
  can change channel or volume there. Its caster ending that session (`DELETE
  /live/sessions/{id}`, as a remote without its connection does) stops the
  device as Stop does, but for a channel they start there meanwhile, which
  goes on.
- Channels cast to Google Cast and AirPlay devices only: the account's own
  Bosh players aren't offered one yet, so Watch plays here when Play goes
  to one, or to a Jellyfin app, and the player says so once, until Play is
  sent somewhere else or the page is loaded again: as the channel starts, or
  at once where Play is sent there while one plays here.

## Copies on other servers

A copy on a source server ([federation.md](federation.md)) plays on a device
like any other: the server asks for a grant, and the device gets the
source's address when the device can reach it, else the home server's
relay. Which is playback's decision; the device never gets a credential.

## Casting from Jellyfin's apps

Jellyfin's apps cast by themselves, without the server's devices:

- **AirPlay** from Swiftfin, Infuse and other Apple apps is the app's own:
  it hands the device the stream the server gave the app. Nothing more is
  needed from the server.
- **Google Cast** from Jellyfin's apps opens a receiver on the device: a web
  page on another origin, which the Jellyfin-compatible API answers
  ([other origins](jellyfin.md#other-origins)).
  - Apps built on jellyfin-web open Jellyfin's own receiver, whose id the
    server gives them, and Streamyfin opens one of its own. These call the
    API with the app's token: `PlaybackInfo`, the stream, its subtitles and
    pictures, and the reports that keep progress.
  - Swiftfin (an experimental setting) and Moonfin open Google's default
    receiver, which is given only addresses: it fetches the HLS stream and
    the subtitle files.

  A receiver's calls are replayed in CI, but no Chromecast is checked before
  a release. [CLI-28](hand-checks.md#clients) checks one by hand.
- Those casts show as Jellyfin sessions, with Jellyfin's controls.

## Network

- Devices fetch the stream from the server, so the server must listen on an
  address they reach. While it listens only on its own computer (behind a
  reverse proxy there), it doesn't look for devices and casts answer
  `cast_unreachable`; the cast menu says why.
- Discovery doesn't cross a Docker bridge network, and a device can't
  reach the server's address on one: Docker's host network makes casting
  work there. Settings → Network, setup's Playback step and the cast menu
  say so when the server is [cut off from the home's
  devices](ops.md#places-for-addresses) there: not in a container with an
  address of its own on the home network, such as macvlan's
  ([deploy/docker](../deploy/docker/README.md#casting)).
- The addresses a device gets are keyed, expiring
  ([api.md](api.md#media-addresses)), on the server's local address, never
  carrying a token.
- **DLNA TVs fetch over plain HTTP**: most refuse HTTPS. A server that
  speaks HTTPS on its port lists DLNA TVs but answers `cast_unreachable`
  for them, saying why ([Open questions](#open-questions)).

## Security

- Only home profiles see and cast to the household's devices
  ([Who may cast](#who-may-cast)); a friend's account never sees the
  network's devices.
- The server talks to devices only on the local network, by the addresses
  mDNS, SSDP or an administrator gave; a device's answers are bounded and
  checked. A DLNA device description is read as XML with no DTDs and no
  external entities, at most 64 KiB, and only from the address that
  answered the search.
- AirPlay pairing keys are secrets: encrypted with `secret.key`, never in
  an answer or a log; in backups only encrypted ([ops.md](ops.md#keys)).
- Casting to another profile's player follows profile switching's rules;
  a cast never gives a device more than the caster's profile may see.
- 10 casts a second to one device at most.

## TVs browsing the server (later)

Under consideration, after DLNA casting: the server as a DLNA media server,
so a TV browses the library from its own menus, as one profile an
administrator chooses for it. Outlined in
[considered/dlna.md](considered/dlna.md#tvs-browsing-the-server).

## Open questions

None at present; DLNA's are in [considered/dlna.md](considered/dlna.md#open-questions).
