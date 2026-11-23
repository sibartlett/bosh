# DLNA

Status: **under consideration** ([PLAN.md](../../PLAN.md#under-consideration)).
Not committed; kept as a design so the decision to take it on starts from
something. Builds on casting ([casting.md](../casting.md)), whose targets,
device rows, finding devices and sessions it uses.

## Casting to DLNA TVs

- **Control** is UPnP's: `AVTransport` to hand the TV the stream, play,
  pause, seek and stop, and `RenderingControl` for volume. The server sends
  the title, artwork address and duration in the DIDL-Lite the TV shows.
- **Streams**: a file the TV plays as it is is served with ranges, so the
  TV seeks itself. A converted one is a single MPEG-TS stream, not HLS,
  which few DLNA TVs play: the transcoder makes it as it makes whole
  files, served as it's made, with DLNA's time-seek header, and a seek
  starts it again from the new place.
- **Headers** DLNA TVs expect (`contentFeatures.dlna.org`,
  `transferMode.dlna.org`) are sent with every stream, from the model's
  row.
- **Next**: DLNA TVs have no queue the server can trust, so the server
  sends the next episode or track itself when one ends.
- Volume, pause and seek work only as far as the TV's own control answers;
  one that refuses a seek on a converted stream gets the stream started
  again from the place asked.


## TVs browsing the server

After DLNA casting, the server as a DLNA media server, so a TV can browse
the library from its own menus. Outlined here; specified if it's taken on.
Jellyfin moved its DLNA server out of its core into a plugin because of
the upkeep, so it stays apart here too: its own crate, `dlna`, off by
default.

- **No sign-in in DLNA**, so a TV that browses gets one profile, chosen by
  an administrator for that device. A new TV is listed in Settings →
  Network as asking, and sees nothing until it is given a profile. The
  profile's libraries and limits apply to everything the TV sees and
  plays, as anywhere else.
- **Local network only**, answering SSDP searches and serving
  `ContentDirectory` on the local address; never through a relay or a
  reverse proxy's public address.
- **Folders** by library, then the kind's own (shows, seasons, episodes),
  with Continue Watching and Recently Added first.
- **Playback** is the same decision as for casting, from the model's row
  above.
- **Progress** is a guess, since a TV reports nothing: the place it last
  fetched from, and watched past 90 %, written as the profile's like any
  player's.
- **Security**: one more listener and one more parser, so taking it on comes
  with its own review: bounded requests, XML without DTDs, and no answer
  that names anything outside the device's profile.


## Open questions

- **DLNA TVs and HTTPS.** Most DLNA TVs fetch only over plain HTTP. Either
  casting to them needs the server on plain HTTP on the local network (as
  most home setups are, with HTTPS from a reverse proxy), which is what
  this page assumes; or the server also answers keyed media addresses, and
  only those, over plain HTTP on its local address while DLNA casting is
  on. The second makes DLNA work everywhere, at the cost of a second
  listener and keys that cross the local network in the clear. Decided
  before DLNA is taken on.
