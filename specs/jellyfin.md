# Jellyfin-compatible API

Status: **draft**. Expect changes. Built so far, in `crates/jellyfin`: the
first slice, for [the early resume check](#the-early-resume-check), served
in front of the server's own API on its port. Signing in with a password
(Jellyfin tokens, kept by accounts, hashed, ended by signing out or after
180 days unused), [system info, ping and branding](#reaching-it),
the movie libraries as views and their
movies (listed, sorted, filtered by played, searched by name), a movie
opened with its media source and streams, resume rows, and artwork from
the blob store. `PlaybackInfo` as the server's decision for the app's
device profile, checking the requested user before starting a playback session; the file played as it is,
with ranges, or the session's HLS stream; and the players' reports,
which keep progress by playback's rules, so it's shared with the web
client both ways; marking played and unplayed (`/UserPlayedItems/{id}`
and `/Users/{id}/PlayedItems/{id}`), with `datePlayed` for sync tools. Shows, their seasons and
episodes, browsed, played, in Next up and Continue Watching, and marked
([Shows](#shows)). [Quick Connect](#quick-connect),
[sessions and remote control](#sessions-and-remote-control) with playback ping validation,
[saved group players](#saved-group-players), remote browsing and recovery of library and watch-state updates,
[discovery](#discovery), and what Swiftfin's players need: the bitrate
test, subtitles beside the stream or drawn in, and Live TV programs as
items ([Playing](#playing)); and what Swiftfin's browsing needs:
signed page indexes, `/Items`' filters and sorts, the filter lists including
undetermined audio, people, similar titles,
item details (including NFO cast, tags and episode ratings), empty theme
results, request validation and changing the
password ([Browsing](#browsing)). Live TV is built, with recordings, timers and generic timer defaults
([Live TV](#live-tv)). `AllowVideoStreamCopy=false` and
`AllowAudioStreamCopy=false` convert what would be copied, and are in the
`TranscodingUrl` ([Playing](#playing)). Favorites are My List and likes
the profile's rating ([Watch state](#watch-state)). Pictures come at the
size apps ask for ([Pictures](#pictures)). Seek previews are
`Trickplay` ([Trickplay](#trickplay)), and intro and credits markers
`/MediaSegments`; collections, playlists and box sets are served
with their folders at the root and in ancestor lists. An administrator
can start an empty collection without naming a library when only one qualifies
([Collections, playlists and editing](#collections-playlists-and-editing),
[Box sets](#box-sets)); Home Assistant signs in with an app password;
Infuse's startup probes are answered. Apps can save
[display preferences](#settings-apps-save) for each profile.
[Moonbase settings and personal API keys](#moonbase-settings), [personal ratings and collection order](#moonbase-ratings-and-collection-order)
and [similar titles](#moonbase-similar-titles-and-download-progress)
are available by default after sign-in. [Moonfin metadata](#moonfin-metadata) and
[external rows](#moonfin-external-rows) use the server’s TMDB connection.
Moonfin can [download a smaller copy](#downloads) and follow its conversion. [SyncPlay](#syncplay) lets the starting profile join a running video.
Not yet: tool tokens and their scopes for activity monitors, editing metadata,
music, and the rest of phase 1c.
Meets JF-1 to JF-6 in the [overview](overview.md#jellyfin-compatible-api-jf).
Starts from Pley's Jellyfin-compatible API (its `jellyfin` module and the
Jellyfin part of its COMPATIBILITY.md), and adds Quick Connect, Live TV,
remote control, discovery, and copies on other servers.

In version 1, phones, TVs and other players connect through this API, with
Jellyfin's own apps and the apps built for Jellyfin. The server answers as a
Jellyfin server would, for what its apps use, by the server's own rules.

Contents: [Shape](#shape) · [Reaching it](#reaching-it) · [Signing
in](#signing-in) · [Quick Connect](#quick-connect) · [Profiles and
users](#profiles-and-users) · [Profiles on the sign-in
screen](#profiles-on-the-sign-in-screen) · [Moonbase settings](#moonbase-settings) · [Ids](#ids) · [What maps to
what](#what-maps-to-what) · [Shows](#shows) · [Home's rows](#homes-rows) · [Playing](#playing) · [Live TV](#live-tv) ·
[Watch state](#watch-state) · [Sessions and remote
control](#sessions-and-remote-control) · [Discovery](#discovery) ·
[Collections, playlists and editing](#collections-playlists-and-editing) ·
[Box sets](#box-sets) · [Activity monitors](#activity-monitors) · [Home Assistant](#home-assistant)
· [SyncPlay](#syncplay) · [Not offered](#not-offered) ·
[Security](#security) · [Apps tested](#apps-tested) ·
[Open questions](#open-questions)

## Shape

- The `jellyfin` crate is built on the same internal interfaces as the
  server's own API (`catalog`, `playback`, `live`, `accounts`), never on the
  `api` crate. A Jellyfin route translates Jellyfin's request into the
  server's terms and the answer back; the rules are the server's.
- The server's own API never takes a field or a behavior only because
  Jellyfin has it. Where Jellyfin needs something the server lacks, this
  crate makes it from what the server has, or doesn't offer it
  ([Not offered](#not-offered)).
- It reports itself as `Jellyfin Server` at the version Jellyfin's current
  apps accept (`/System/Info/Public`), kept current as they move; apps
  check it, and some take no server older than a recent version.
- Answers are JSON in Jellyfin's names and casing; paths and query
  parameters are read in any case, lists repeated or joined by commas, as
  Jellyfin reads them.

## Reaching it

- **On the server's port**: a path only Jellyfin's API has (`/Items`,
  `/Users`, `/Videos`, `/Audio`, `/Shows`, `/LiveTv`, `/LiveStreams`,
  `/Sessions`, `/System`, `/QuickConnect`, `/UserViews`, `/socket`, and
  every other family of its API) goes to it. The server's own API is under
  `/api/v1` and the web client at `/`, so paths don't meet; a path both
  could claim (`/Libraries`, `/Collections`, `/Library`, `/Playlists`,
  `/Search`, which the web client's pages use too) goes to Jellyfin's only
  with a Jellyfin app's `Authorization: MediaBrowser …` header or token,
  so reloading a web page there opens the page.
- **No port of its own**: Jellyfin's apps take an address with any port,
  and [discovery](#discovery) tells them the server's. Where something must
  find it on Jellyfin's 8096 (an app set up for a Jellyfin that Bosh
  replaces, or a tool that can't be told another port), publish the server
  itself there: `-p 8096:2674` in Docker, or `listen = "8096"`
  (`BOSH_LISTEN`) otherwise.
- **From away**, at Bosh's address, whichever way it's reached
  ([remote.md](remote.md)): apps need nothing but the address.
- Answers are never pages: they carry `Content-Security-Policy:
  default-src 'none'; frame-ancestors 'none'; sandbox`,
  `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff` and
  `X-Robots-Tag: noindex, nofollow`.
- **Before sign-in**, `GET /System/Info/Public` gives the server's name,
  ID, product, version and setup status. Bosh leaves the operating system
  blank and omits the local address. A signed-in app gets the socket port
  and stable Cast receiver from `GET /System/Info`. It gets no host paths,
  architecture or restart control.
- **GET and POST `/System/Ping`** return the JSON string `"Jellyfin Server"`
  with `application/json; charset=utf-8`, even when an app asks for plain text.
- **Branding** is public. `/Branding/Configuration` gives only
  `SplashscreenEnabled: false`. Both `/Branding/Css` and `/Branding/Css.css`
  return an empty UTF-8 style sheet.

### Other origins

A Google Cast receiver is a web page on another origin, and its browser
lets it read only what allows that
([casting.md](casting.md#casting-from-jellyfins-apps)).

- **Every answer of this API**, its streams, subtitles, pictures and errors
  included, carries `Access-Control-Allow-Origin: *` and exposes
  `Content-Length`, `Content-Range` and `Accept-Ranges`. None carries
  `Access-Control-Allow-Credentials`: a request is let in by its token or
  its keyed address, never by a cookie.
- **A browser asking first** (a preflight `OPTIONS`) is answered 204
  without a token, on this API's paths alone. It may send `GET`, `HEAD`,
  `POST` and `DELETE`, with `Content-Type`, `Range`, `Accept`, the language
  headers and an app's own: `Authorization`, `X-MediaBrowser-Token` and any
  `X-Emby-…`. On a path the
  web client has too (`/Playlists`), it's this API's when it asks to send
  one of an app's headers.
- **Signing in and passwords are closed to other origins**:
  `/Users/AuthenticateByName`, `/Users/AuthenticateWithQuickConnect`,
  `/QuickConnect/…`, `/Users/Password` and `/Users/{id}/Password` answer
  without these headers and refuse a preflight. A receiver is handed its
  app's token, so it needs none of them. Open, any site could have its
  visitors' browsers guess passwords from their homes' addresses, which
  counts against the account's sign-in limits.
- **An app that carries its own web pages** names its origin as `null` or
  `file://`, or not at all. No request is refused for that, the socket's
  included, but `null` gets no more than any other origin, since any site
  can send it. So the app signs in only where what runs it doesn't enforce
  these rules.

## Signing in

Four ways, each giving the app a token of its own:

| Way | For |
|---|---|
| Name and password (`POST /Users/AuthenticateByName`) | Accounts without two-step sign-in, on apps that ask for them |
| Name and an app password ([accounts.md](accounts.md#apps-and-tools)) | Apps that ask only for a name and password (Home Assistant), for any account, two-step included |
| Quick Connect ([below](#quick-connect)) | Any account, two-step included; TVs, where typing is slow |
| A token made in the web client (Apps and devices → New token), not built yet | Tools and scripts: activity monitors, sync tools |

- **Tokens** are Jellyfin tokens
  ([accounts.md](accounts.md#apps-and-tools)): named after the app and
  device its `Authorization` header gives ("Findroid on Pixel 8"), listed in
  the web client's Apps and devices, and ended there. A token will have
  scopes: `library`, `play`, `lists`, `live` and `remote` always
  ([accounts.md](accounts.md#scopes)); `manage` (collections and metadata,
  administrators only) and `activity` (everyone's playback, administrators
  only) only on tokens made in the web client. Not built yet: there are
  no tool tokens and no scopes, so every token is an app's sign-in, with
  what its profile may do.
- **Name and password** go through the server's own sign-in checks: attempt
  limits per name and address, disabled accounts refused. An account with
  two-step sign-in is refused (`401`) with a message that says to use Quick
  Connect; so is every account while the server requires two-step
  sign-in, and every account's password while password sign-in is off
  ([accounts.md](accounts.md#password-sign-in)). An account that signs in
  only through single sign-on ([accounts.md](accounts.md#single-sign-on))
  has no password to give. The refusal for two-step comes only once the
  password is found right; a wrong one is a plain `401`, and counts toward
  the limits. While password sign-in is off, no password but an app
  password is checked: every other is refused the same, right or wrong,
  and isn't counted, so the answer tells an outsider nothing. Answers
  other than streams, starting a play, Live TV's and the socket's take at
  most 30 seconds, the
  request's body included, as the server's own API's do, so a sign-in
  sent a byte at a time doesn't hold its connection.
  Changing the password from an app (`POST /Users/{id}/Password`) is
  refused for an account with two-step sign-in: it's changed in the web
  client, which asks for the second step. An app password is taken in place of the password, with the
  account's sign-in name, for the profile it was made for, two-step or
  not; signing in with it again from the same `DeviceId` ends that
  device's earlier token. The body must be JSON, as Jellyfin's is,
  so another site's page can't send it without asking first.
- Apps send the token as Jellyfin's do: in `Authorization: MediaBrowser
  …, Token="…"` (also `Emby`, and as `X-Emby-Authorization`), in
  `X-Emby-Token` or `X-MediaBrowser-Token`, or as `api_key` or `ApiKey` in
  the query.
- Nothing administers the server through this API, whatever the token.

## Quick Connect

Jellyfin's own Quick Connect, so apps that offer it work unchanged.

1. The app asks for a code: `POST /QuickConnect/Initiate`, with its
   `Authorization` header naming the app and device (a `DeviceId` is
   needed: without one, `400`). The answer has a six-digit `Code` to show
   and a `Secret` the app keeps.
2. The person opens **Quick Connect** in the web client, signed in (two-step
   included), and types the code. The page shows the app, the device and
   where the request came from (the home network, or the address: no
   country until the server can place addresses), and asks which profile
   to sign in
   ([Profiles and users](#profiles-and-users)); a profile with a PIN asks
   for it. Approving calls the server's own API, not Jellyfin's.
3. The app polls `GET /QuickConnect/Connect?Secret=…` until `Authenticated`
   is true, then signs in with `POST /Users/AuthenticateWithQuickConnect`
   and its secret, and gets its token, as a password sign-in answers.
   Jellyfin's `secret` is matched in any letter case, and every `Connect`
   answer carries the `Secret` again, as Swiftfin's decoder needs.

Rules:

- A code lasts 10 minutes and is used once; a secret only signs in the
  device that started it (the same `DeviceId`; Jellyfin itself doesn't
  check). Approved near its end, it waits a minute more for the app's
  next look. An unknown or used secret answers `404`.
- Codes are 6 digits, so approving is limited: 10 wrong codes in a
  minute for a person locks Quick Connect for them for 10 minutes. Starting
  codes is limited per address (an IPv6 address's /64 counted as one):
  20 in 10 minutes. At most 100 wait at once from one network (an IPv4
  address's /24, an IPv6 address's /48), and at most 10,000 from away
  from home in all; codes asked from a local network (private,
  link-local, unique-local or this computer's, but Tailscale's on both
  families, and not the server's own global networks, which may be a
  hosting provider's) don't count toward the second bound, so the household's own apps get theirs whatever floods
  in from outside. Forwarded requests from a proxy the owner hasn't
  named count toward both bounds.
- The token remembers it came by Quick Connect and which profile
  approved it, for [Apps and devices](accounts.md#apps-and-devices).
  Straight after approving, the approval can be undone
  ([accounts.md](accounts.md#quick-connect-approval)): before the app
  signs in it never does; after, the app it signed in ends.
- A code can only be approved by someone signed in, so guessing one gets
  nothing; the risk is someone being talked into approving another's code,
  which the page's warning and the device's details are there to stop.
- `GET /QuickConnect/Enabled` says whether it is on, as a bare `true` or
  `false`. On by default; the administrator turns it off in Settings →
  Other apps, which ends the codes waiting. Off, `Initiate` and `Connect`
  answer `401`, as Jellyfin's do (Moonfin shows "Quick Connect is
  disabled" from it; Swiftfin hides its button from `Enabled`).
- Other apps signed in through this API can't approve codes
  (`POST /QuickConnect/Authorize` answers `403`): only the web client,
  where the person is fully signed in, can.

## Profiles and users

Jellyfin has users; the server has accounts with profiles. Each profile is a
Jellyfin user to the apps:

- A token is for one profile: its watch state, its limits, its lists.
- **Quick Connect** asks which profile, so any profile can be added to a
  device this way. Jellyfin's apps keep several users on one device and
  switch between them, so a household adds each profile once and then
  switches in the app, with nothing to type.
- **Name and password** sign in the account's main profile, unless the name
  is a profile's as the sign-in screen lists it (below).
- **A user's `Name`** is the name it signs in with, as Jellyfin's is:
  tools that import users (LatestArr) take it as the username. The main
  profile's is its account's name, whatever the profile is called;
  another profile keeps its own name, without its account's. It signs in
  by Quick Connect or an app password until the sign-in screen lists
  profiles (below).
  It is the same wherever the API gives a user: the sign-in answer,
  `/Users/Me`, `/Users`, `/Users/{id}` and the sessions' `UserName`.
  Apps greet the user by it, as they greet Jellyfin's by its username.
- **Google Cast**: a user's `Configuration.CastReceiverId` and
  `/System/Info`'s `CastReceiverApplications` name Jellyfin's stable
  receiver (`F007D354`), as Jellyfin does by default. Apps built on
  jellyfin-web start Google Cast only with it.
- `/Users/Me` is the token's profile, and `/Users` lists only it, to any
  token, an administrator's included; `/Users/{id}` answers only for it.
  A user id in a path (`/Users/{id}/Items`) must be the token's, except
  for [item data](#watch-state).
- **With tool tokens** (not built yet), as Pley does it: to a token with
  `activity`, `/Users` lists every profile but disabled ones, sorted by
  id, for tools that import users (LatestArr) and monitors. A profile
  other than the token's is listed by its id, name and picture only, with
  none of its preferences, rights, password state or dates, and
  `/Users/{id}` answers the same for it.
- **The profile's picture** is its user's (`PrimaryImageTag`; `/UserImage?userId=` and `/Users/{id}/Images/Primary`). With a
  token, any profile of its account's shows. Apps' image loaders send no
  token, so without one it loads with its `tag`, which is keyed for the
  token it was given to: a profile's id alone opens nothing, and a tag
  opens nothing once its token ends.
- **Changing the password** (`POST /Users/Password`, `{"CurrentPw",
  "NewPw"}`): the password is the account's, not a profile's, so only a
  token for the account's main profile changes it, with the current one,
  by the same rules and sign-in limits as the web client
  ([accounts.md](accounts.md#passwords)). Everything else signed in to
  the account ends (its sessions, its other Jellyfin tokens, its app
  passwords and Quick Connect requests); the token it was changed from
  stays. Another profile is refused (403), a wrong current password is
  403 and a weak new one 400, as Jellyfin answers them.

### Profiles on the sign-in screen

Jellyfin's apps can show a server's users on their sign-in screen, as faces
to pick. The server can list profiles there, Plex-style:

- **Off by default.** The administrator turns it on for the server; then
  each account chooses which of its profiles are listed (all by default),
  and can hide them all.
- **Only on the local network.** `/Users/Public` lists profiles only to
  requests from the local network (a reverse proxy's forwarded address is
  believed only from proxies the owner named,
  [remote.md](remote.md#named-proxies)); from anywhere else
  it lists no one, so no names show before signing in.
- **What shows**: each listed profile's name and picture. Where two
  accounts have a profile of the same name, the account's name is added
  ("Kids · Alice").
- **Picking a face still signs in.** The app asks for a password: the
  account's password signs in that profile, with the name as listed. A
  profile with a PIN, and every profile of an account with two-step
  sign-in, can't sign in by password; the app's Quick Connect button does
  it, and the web client asks which profile.
- Listing profiles gives no access to them: the same attempt limits apply
  as to any password sign-in, per listed name and per address.

### Settings apps save

`POST /Users/{id}/Configuration` and `POST /Users/Configuration` take the
whole `UserConfiguration`, which jellyfin-web sends back for any change to
its settings. Both write only to the token's profile. A different user in
the path or the `userId` query gives 404, even for an administrator or
another profile on the same account. The next sign-in returns the saved
values in `User.Configuration`. `GET /Users/Me` returns them in `Configuration`.

- **`OrderedViews`**: the order of the libraries, as the profile's own
  ([catalog.md](catalog.md#peoples-data)), so the web client has it too.
  The libraries it names swap places among themselves and the rest keep
  theirs, one the profile doesn't see included. The Collections, Box sets,
  Playlists and Live TV views stay after the libraries. An empty list, or
  the order there is, changes nothing. It's read back empty while the
  profile follows the shared order, so saving another setting doesn't make
  that order its own.
- **`AudioLanguagePreference`**, **`SubtitleLanguagePreference`** and
  **`SubtitleMode`**: the profile's Audio, Subtitle language and Subtitles
  ([playback.md](playback.md#audio)), in the web client too, where they mean
  the same:

  | Jellyfin | Bosh |
  | --- | --- |
  | A language of `/Localization/Cultures`, by any of its codes | That language |
  | Audio in `OriginalLanguage` | The original language |
  | `Smart` | Subtitles when it isn't my language |
  | `Always` | Subtitles always |
  | `OnlyForced` | Subtitles off, which still shows forced ones |

  They're read back as Bosh has them, a language by its bibliographic code
  (`fre`) with no region, and "Your language" as the language it is. These
  change nothing: no language ("Any language"), the modes `Default` (by the
  file's flags) and `None` (not even forced ones), which Bosh doesn't have,
  and any value sent back as the app last read or sent it. So saving another
  setting keeps a language's region, doesn't turn "Your language" into a
  choice of one, and doesn't undo what was changed in Bosh since the app read
  them. What each app read is remembered until the server restarts; after
  that, what it sends is compared with the settings as they are.
- **`EnableNextEpisodeAutoPlay`** ("Play next episode automatically"): the
  profile's [Autoplay](playback.md#the-queue), in the web client too. A value
  sent back as the app last read or sent it changes nothing, as for the
  languages, and neither does one that isn't true or false.

Bosh accepts the other fields without saving them. `PlayDefaultAudioTrack`
always reads false because Bosh looks for the profile's language first.
`MyMediaExcludes` and `LatestItemsExcludes` always read empty. jellyfin-web
sends every library as shown, even those the profile hides in Bosh. Changing
the order keeps those libraries hidden on Home and in navigation. Libraries
outside the profile's limits never appear in its order.

`GET /DisplayPreferences/{id}?client=…` returns the sort and custom
settings the app last saved for this profile, even after a new sign-in or
a server restart. The token can only read or write its own profile. As
for configuration, a different `userId` gives 404. The path and query
choose the set, regardless of `Id` and `Client` in the body. Both names
are case-sensitive. Bosh returns the literal ID, including [Home
Assistant's `usersettings`](#home-assistant), and uses `emby` when the
client is omitted.

`POST` to the same address replaces the set and returns 204. A field left
out takes its default, just as on the first GET. Sending `{}` resets the
set and frees its place. The app can read back its Home sections in
`CustomPrefs`. These settings never change Bosh's [Home rows](catalog.md#home-and-rows),
library visibility or the order of titles in Bosh. Other display fields
keep their defaults. Jellyfin 12.4 returns a UUID for the ID and adds six
built-in preferences to the app's custom entries. Bosh returns only what
the app saved.

- `SortBy` defaults to `SortName`. The app's sort name can take up to 128
  UTF-8 bytes. `SortOrder` takes `Ascending` (the default) or `Descending`,
  in any case.
- `CustomPrefs` defaults to an empty object. It holds up to 128 keys of up
  to 128 UTF-8 bytes each. Each value is a string of up to 4,096 UTF-8
  bytes or null. Keys keep their case.
- A profile can keep 256 combinations of client and preference ID, each
  with up to 32 KiB of compact JSON for the three fields together.
  Updating an existing set still works at the limit. The client and ID
  can each have up to 64 characters. Neither can contain the Unicode
  replacement character, which could stand for malformed UTF-8. The client,
  ID, sort name and custom keys must be nonblank and free of control characters.
- An invalid key, repeated client, malformed JSON object, invalid field
  or exceeded limit gives 400 and leaves the previous set intact.

jellyfin-web reads `/System/Configuration/encoding` before it draws ASS
subtitles. It's told there is no fallback font; every other part of the
server's configuration is `404`.

### Moonbase settings

Bosh enables Moonbase discovery by default. After sign-in, `GET /Moonfin/Ping`
returns 200 with Bosh's version, `installed`, `settingsSyncEnabled` and
`recommendationsSupported` true. [Five TMDB flags](#moonfin-metadata) depend on the connection
and profile. Other flags are explicitly false, including push, messages and avatars. Bosh omits
`defaultSettings`. The optional `profile` is global (the default), desktop,
mobile or tv, ignoring case. Unknown names give 400.

[Moonfin Web 3.2.0](../docs/moonbase-compatibility.md) can offer unsupported
controls and upload settings automatically when a saved profile exists.
Moonfin can include personal TMDB and MDBList keys. Bosh syncs them
automatically. Use HTTPS and trust both the server and its TLS proxy.
Any app with a live Jellyfin token for this profile can request the
resolved keys for any device type. Bosh never uses them for provider
requests or shares its own TMDB key.
The [settings audit](../docs/moonfin-settings.md) lists the released
client's fields, defaults and provider requests separately from Bosh's support.

Ping and the following calls under `/Moonfin/` require a live Jellyfin token
(401 otherwise). Only the signed-in Bosh profile can read, write or subscribe.
On Settings routes, a different `userId` in the query gives 404, even for
administrators. No route takes a target user in the path. Signing out leaves preferences intact.
Deleting the Bosh profile deletes them. They never change Bosh playback,
Home, library access or Jellyfin display preferences.

- `GET Defaults` gives an empty object. Bosh sets no defaults. Direct sync is
  enabled. A disabled sync policy returns 503 for every Settings method,
  including the stream, and leaves Defaults available. There is no runtime switch.
- `GET Settings` returns 404 when absent. Otherwise it returns `schemaVersion`
  2, `lastUpdated` in Unix milliseconds, `lastUpdatedBy` set to `unknown`,
  `syncEnabled` true, `global` and the nonempty device objects. HEAD gives
  the same status without a body.
- `POST Settings` takes a `settings` object with optional `global`, `desktop`,
  `mobile` and `tv` objects. Each accepts the 396 ordinary fields in the
  [3.2.0 inventory](../tools/jellyfin/moonfin_settings.jsonl). They include
  appearance, Home rows, playback, subtitles and the clock. Upgrading keeps
  each saved clock and autoplay choice, including false and inheritance.
- The outer `mergeMode` defaults to `merge`. A merge updates only supplied
  choices on the named layers. False, zero and allowed empty lists count.
  Lists and encoded preferences replace their previous value. In `seerrRows`
  only `rowOrder` counts. Explicit `replace` replaces all four layers,
  dropping omitted ordinary preferences. A replacement can include empty objects, as
  in a device-only read. Each nonempty layer must then have a supported
  ordinary value. Concurrent saves apply in database write order.
- `POST Settings/Profile/{profile}` merges `profile` into one layer. Both
  saves give 200 with `Success`, `Created` and the caller's `UserId`. A full
  client upload can override newer edits and pin inherited choices.
- Saves require JSON (415), at most 256 KiB (413), including discarded
  fields. Duplicate keys, more than eight levels of containers, malformed
  JSON, a schema other than 2, invalid mode, null or mistyped ordinary
  fields, invalid choices, no supported values or a resulting layer over
  48 KiB give 400 and change nothing. Device names in paths ignore case.
  Unknown names give 400. Field names are case-sensitive.
- Bosh validates [scalar and list choices](../crates/jellyfin/src/moonbase/settings/fields.rs)
  and [row formats](../crates/jellyfin/src/moonbase/settings/layout.rs).
  It discards other credentials, tokens, device and server controls, client IDs,
  history maps and unknown fields, even inside objects and encoded row
  styles. It never logs, stores, forwards or returns those values. There
  are no custom themes. Only [TMDB references](#moonfin-external-rows)
  can define a custom row. Library, collection and studio IDs and genre
  names must be visible to the caller.
  Stale references disappear from both reads while access is missing.
- Both saves accept `tmdbApiKey` and `mdblistApiKey` only directly in
  a profile layer. A merge can contain keys alone. Missing, null, blank
  and literal `"null"` leave that key alone even on replacement. Otherwise
  require a string of up to 2,048 ASCII letters, digits or `-._~`. Reject
  Bosh sign-in token shapes (64 hex digits). Invalid keys give 400 and
  cancel the whole save.
- Bosh [seals](../crates/accounts/src/moonbase/keys.rs) each key separately
  with a dedicated purpose, binding profile, target and provider. Only
  `GET Settings/Resolved/{profile}` returns keys, with `private, no-store`.
  Each device key overrides its global key. An unreadable override hides
  that key entirely. A save that needs a missing server key or would
  overwrite an unreadable key fails with 503. Restore the matching
  [server key](ops.md#keys) or reset that layer. Backups can restore old
  keys. Raw settings, defaults, Ping, events, logs and caches omit them.
- `GET Settings/Resolved/{profile}` returns a flat object. For each choice
  try the saved device value, saved global value, device default and global
  default in order. Omit missing choices and return 404 if none apply.
  Home sections and order come from one layer. Sort sections by
  order, keep ties in input order, renumber and derive the enabled order.
  An order alone supersedes detailed sections. Discarding dynamic rows
  alone never clears a layout. Media bar mode determines the old switch.
  A switch alone selects `moonfin` or `off`.
- `DELETE Settings/Profile/{profile}` restores inheritance for one device.
  Deleting global this way gives 400. `DELETE Settings` resets everything.
  Both resets return 200 even if already clear. They delete the affected
  personal keys too. Clearing the last preference and key removes the record.
  A reset that overtakes an upload of an affected key after authorization
  and before commit cancels the whole save with 409. A later upload can
  restore a local copy. Deleting the profile removes all its saved keys.
- `GET Settings/Stream` sends a connected comment and a heartbeat after
  30 idle seconds. A committed change, including a reset, sends only
  `{"type":"settingsUpdated"}` as a server-sent event. Identical saves send
  nothing. One pending event covers all changes since the last delivery.
  Reconnect and read again after a disconnect. Bosh limits streams to eight
  per profile and 128 per server (429). It checks the original credential
  before each delivery and when sign-ins end. Revocation, expiry, failure
  to verify or server shutdown closes the stream. Switching users in an
  app requires a new subscription with the new user's token. Separate
  valid sign-ins on one device never share a subscription.

## Ids

- **Works, collections, playlists, people, channels and programs**: the
  catalog's UUIDv7, written as Jellyfin writes ids (32 lowercase
  hexadecimal characters), and read with dashes or capitals too. They're
  unique across servers already, and every request checks access, so
  nothing is gained by hiding them.
- **Media sources** (`MediaSourceId`) are 32 hexadecimal characters too,
  made per sign-in and keyed with the server's key, because players open
  streams, subtitles and seek previews with them alone, without a token. A
  media source id works only while its sign-in does, from where its token
  may be used, for what its profile may see. They are GUID-shaped, unlike
  Pley's 64-character ones, because Jellyfin for Android TV reads them as
  GUIDs.
  [SyncPlay](syncplay.md#how-syncplay-uses-bosh-playback) uses a separate
  source id for each joined stream. That id requires the app’s sign-in.
  It identifies a stream for playback, reports and seek previews.
  Use the queue's item id for the title. Only catalog source ids can
  stand in for it.
- **A media source's id in place of a title's**: Jellyfin gives a title's
  first source the title's own id, so Moonfin on Roku asks for a title by
  its source's. The sign-in an id was given to can use it for its title:
  the item, PlaybackInfo, what's watched and favorite, play reports, media
  segments, seek previews and pictures. Playlists, collections, deleting
  and playing on another device take the title's own id alone, which every
  answer gives. The answer is that version, listed first, and progress
  counts against its length. What the profile may see is checked as for the
  title's own id. The last 65,536 ids given out are known, until the server
  restarts; past that, such a request answers 404 until the app lists the
  title again.
- **A play report naming the title's own id** and no play counts against
  the app's latest play of the title, whatever its `MediaSourceId`: some
  apps name the first version listed whichever they play. But one whose
  `MediaSourceId` names another version the app played is of that play, and
  counts against its length, once the app has named the latest by its own
  version; and, that play never stopped, in the 30 seconds after the latest
  is asked for, until it begins. Late with the latest playing, it changes
  nothing remotes are shown.
- **HLS streams** are reached by their session's id (128 random bits),
  while the token that started them works.
- **Pictures** answer without a token for an id the server gave out, and
  with a token only for what its profile may see. By a person's name,
  which anyone can guess, they need a token.
- Files are shown by name alone (`Path: "/Heat (1995).mkv"`), never where
  they are.

## What maps to what

| The server | Jellyfin |
|---|---|
| Library `movies`, `shows`, `music`, `videos` | View (`CollectionFolder`), with [its cover](#libraries-covers) and `CollectionType` `movies`, `tvshows`, `music`, `homevideos` |
| Library `audiobooks` | When they arrive: `books`, with `AudioBook` items |
| Library `podcasts` | Not offered: Jellyfin has no podcast type, so podcasts are only in the web client and, later, the native apps |
| Movie, show, season, episode | `Movie`, `Series`, `Season`, `Episode` |
| Artist, album, track | `MusicArtist`, `MusicAlbum`, `Audio` |
| Video group, video | `Folder`, `Video` |
| Extra | `LocalTrailers` (trailers), `SpecialFeatures` (the rest), each with its own watch state |
| A work's copies | Its `MediaSources`, named by edition and, for copies on another server, the server ("4K · Alice's server"), best first by the server's choice |
| A copy's streams | Its `MediaStreams`; a video's `BitDepth` is the one the server decides by: the probe's, or 10 for HDR or `Main 10` HEVC the probe gave none for ([playback.md](playback.md#how-a-copy-plays)). `IsHearingImpaired` is the track's mark or its title's `SDH`. Jellyfin's streams have no audio-description or commentary flag, so a track marked as one whose title doesn't say so has "Audio Description" or "Commentary" in its `DisplayTitle`; nor an original-language one. A video's `DisplayTitle` names its size by its width too, as its qualities do ([playback.md](playback.md#quality)): 1920×800 is "1080p", 3840×1600 "4K" |
| Collection | `BoxSet`, in the Collections view |
| Box set | `BoxSet`, in the Box sets view ([Box sets](#box-sets)) |
| Playlist | `Playlist`, each entry with its own `PlaylistItemId` |
| My List | Favorites (`IsFavorite`) |
| Rating (1 to 10) | `UserData.Likes`: a like is 10, a dislike 1; a rating from the web client reads as a like at 7 and above |
| Continue Watching, Next Up | `/UserItems/Resume`, `/Shows/NextUp` |
| Home's Coming soon, then the calendar's coming episodes | `/Shows/Upcoming` ([Home's rows](#homes-rows)) |
| Home's Because you watched | `/Movies/Recommendations` ([Home's rows](#homes-rows)) |
| A profile's library order | `UserConfiguration.OrderedViews` (read, and saved when an app changes it), and the order `/UserViews` and `/Items` list the libraries in ([Settings apps save](#settings-apps-save)) |
| A profile's audio and subtitle settings | `UserConfiguration`'s `AudioLanguagePreference`, `SubtitleLanguagePreference` and `SubtitleMode` ([Settings apps save](#settings-apps-save)) |
| A profile's Autoplay | `UserConfiguration.EnableNextEpisodeAutoPlay` ([Settings apps save](#settings-apps-save)) |
| Credits | `People`, and `Person` items |
| Intro and credits markers | `/MediaSegments/{id}`: `Intro`, `Outro` |
| Ad breaks (under consideration) | `/MediaSegments/{id}`: `Commercial` |
| Seek previews | `Trickplay`, sheets at the one width the server makes, 320 ([Trickplay](#trickplay)) |
| Channel, program, recording | `TvChannel`, `Program`, `Recording` ([Live TV](#live-tv)) |
| Recording rule | `SeriesTimer`; a single recording, `Timer` |

Browsing, search and listings (`/Items` with its filters and sorts,
`/Items/Latest`, `/Shows/{id}/Episodes`, `/Genres`, `/Studios`,
`/Persons` and the rest Pley answers, but not `/Search/Hints`) run on the catalog's listings and
their indexes, paged by `StartIndex` and `Limit` over the catalog's keyset
pages.

## Shows

A library of shows is a view with `CollectionType` `tvshows`; its shows are
`Series`, their seasons `Season` and their episodes `Episode`, by the
catalog's shows, seasons and episodes ([catalog.md](catalog.md)), with the
same limits as the server's own API: an episode is seen where its show is.

- **Browsing**: `/Items` with `ParentId` a library (its shows; with
  `IncludeItemTypes`, its seasons or episodes too, unless `Recursive` is
  `false`: as in Jellyfin 12, item types search a library where `Recursive`
  isn't given), a show
  (its seasons; with `Recursive`, its episodes) or a season (its
  episodes); `IncludeItemTypes` `Series`, `Season`, `Episode`;
  [sorted](#browsing) as a library is; filtered by `IsPlayed` (a season is played when
  every episode here is; a show, every one here but its specials, as
  [catalog.md](catalog.md#next-up) counts, or its specials when they're
  all it has here) and `IsResumable` (movies and episodes, also with no item
  types; the shows and seasons partly watched that Jellyfin 12 lists too
  aren't). Items named by `Ids`
  come in the order asked unless a sort is: then as a library sorts them,
  with Live TV's channels and programs after, in the order asked.
- **`/Shows/{id}/Seasons`**, with `IsMissing`, `IsSpecialSeason` and
  `AdjacentTo`; **`/Shows/{id}/Episodes`**, with `SeasonId` (Swiftfin
  sends the season's id in the path too), `Season`, `IsMissing`,
  `StartItemId`, `AdjacentTo`, `StartIndex` and `Limit`. Seasons come by
  number, specials first, as Jellyfin orders them; a show's episodes
  come in its run's order, specials after. The episode list omits
  `UserData` with `EnableUserData=false`. Even with
  `EnableTotalRecordCount=false`, its total counts every matching episode
  before paging.
- **Missing and to-air episodes** and seasons with nothing here are
  listed only with `IsMissing=true`, with `LocationType` `Virtual`, as
  Jellyfin does with missing episodes not shown; named by `Ids`, or
  opened by id, they're there unless `IsMissing=false`.
- **Specials** are season 0. `AirsBeforeSeasonNumber` and the like aren't
  sent: the catalog has no such data yet.
- **A file of two episodes** is one item, the first's, with
  `IndexNumberEnd`. The second is an item of its own when the profile also
  sees a separate file of it ([catalog.md](catalog.md#copies)). A profile
  whose limits hide one of the two has neither, nor the file as a source
  of either ([catalog.md](catalog.md#access)). Apps read `IndexNumberEnd` as every
  episode up to that one, so it stops at a gap: a file of three whose
  second is an item of its own has none.
- **Fields**: `SeriesId`, `SeriesName`, `SeasonId`, `SeasonName`,
  `ParentIndexNumber`, `IndexNumber`, `ChildCount` (a show's seasons
  here, a season's episodes here), `PremiereDate`, `RunTimeTicks`,
  `Status` (`Continuing` or `Ended`), and `UserData` with
  `UnplayedItemCount` and `PlayedPercentage` on a show or season.
- **Pictures**: a show's `Primary`, `Backdrop`, `Thumb` and `Logo`; a
  season's own poster; an episode's still as its `Primary`. Seasons and
  episodes carry their show's as `SeriesPrimaryImageTag`,
  `SeriesThumbImageTag`, `ParentBackdropImageTags`, `ParentLogoImageTag`
  and `ParentThumbImageTag`, with the show's id.
- **`/Shows/NextUp`**, with `SeriesId`, `ParentId`, `NextUpDateCutoff`,
  `DisableFirstEpisode`, `EnableResumable` and `EnableRewatching`, by
  [catalog.md](catalog.md#next-up)'s rules (with `EnableRewatching=false`,
  a show gone through again is left out), answered by the catalog's
  Next up (`catalog::next_up`), so it agrees with the web's Continue
  Watching and the queue: after the episode watched last, the next one
  here not watched; going through again goes on to the next one;
  specials, missing episodes and ones hidden by limits are left out. An
  episode being seen again is in Resume, and leaves Next Up as it is
  until it's finished. Bosh includes rewatches by default, as the
  web client does. Jellyfin 12.4 needs `EnableRewatching=true` for them.
- **Continue Watching** (`/UserItems/Resume`, `/Users/{id}/Items/Resume`)
  has episodes as well as movies, with `ParentId` a library, show or
  season. Movies and episodes watched before and stopped part way again
  are there too, still `Played`, with their `PlaybackPositionTicks`; every
  episode part way is listed, where Bosh's own row has one card for a
  show. They're paged by `StartIndex` and `Limit` (50 without one) once
  what's asked for is kept, however many there are. All are `Video`, so `MediaTypes=Audio` or `Book` has none:
  jellyfin-web's Home asks for the three apart, as Continue Watching,
  Continue Listening and Continue Reading.
- **`/Items/Latest`**: with `GroupItems` (the default), a show with more
  than one new episode is listed as the show, its `ChildCount` the new
  episodes; one with one, as the episode. For `Series` alone, the shows
  themselves, grouped or not, as in Jellyfin: each once, the one whose
  newest episode arrived last first, without a `ChildCount` of new
  episodes. A profile's limits count there: a show goes by the newest
  episode it sees in that library, and is left out where it sees none.
  With `IsPlayed`, only those played or not (a show, every episode of it
  here), looked for in the whole library.
  Episodes are grouped from the latest 500 of them in each library, so a
  show with more new ones than that leaves fewer beside it.
- **Playing** an episode is as a movie: `PlaybackInfo`, the stream, the
  reports. Marking a show or season played or unplayed marks it as the
  web's show and season marks do (`catalog::episodes_to_mark`): its
  aired episodes here, a show's specials apart unless they're all it
  has. Marking a file of two episodes marks both. A show's counts are
  the catalog's (`catalog::show_counts`), a double episode's file once.
- **Not yet**: missing episodes shown among the others (Jellyfin's
  `DisplayMissingEpisodes`), `AirsBefore…`, and a show taken off
  Continue Watching leaving Next up. `/Shows/Upcoming` answers Coming
  soon ([Home's rows](#homes-rows)).

## Home's rows

Jellyfin apps draw their own home screens from fixed sections (Continue
Watching, Next Up, Latest in each library), not from the server's rows,
so Home's rows ([catalog.md](catalog.md#home-and-rows)) reach them where
Jellyfin has a place for each. Works only: a title that isn't here, a
Requests row or a request never does ([Not offered](#not-offered)).
Replaced in RQ9, built in RQ10.

- **Because you watched**: `/Movies/Recommendations` (jellyfin-web's
  Suggestions tab) answers it as one category, `RecommendationType`
  `SimilarToRecentlyPlayed`, its `BaselineItemName` the title it's from
  and its `Items` the row's works the profile may see, movies and shows
  as the row holds them, the latest arrivals among them, as Jellyfin's
  apps have no carousel to leave them to (`ParentId` narrows them to a library,
  `ItemLimit` caps them, 8 unless asked, as Jellyfin's own); none when
  the row has none. Jellyfin's other
  categories (Has director from recently played and the like) aren't
  answered.
- **Coming soon**: `/Shows/Upcoming` answers its episodes, soonest
  first, by the same rule (followed shows, today to 90 days by the
  server's time zone). With `ParentId`, it checks the shows together
  for membership in that library before `StartIndex` and `Limit` page
  the episodes, each with `PremiereDate` and `LocationType` `Virtual`
  until it's here. The calendar's other coming episodes join it when
  the calendar is built.
- **Top Unwatched** is a collection, a `BoxSet` in the Collections view
  as every collection is, wherever administrators put it on Home.

## Browsing

Browsing movies, shows and episodes (`/Items` across a library, or
everywhere, with `Recursive` or a filter) runs as one catalog query
(`Catalog::query_works`), its filters, sort and page in it and the
profile's limits in it as everywhere else. Seasons and the children of a
show or season are listed from the show, as [Shows](#shows) says.

On the following GETs, a `Limit` that can't be read as a signed 32-bit
integer gets 400, even when the list would be empty.

- `/Items`, `/UserItems/Resume`, `/Items/Latest` and their
  `/Users/{user}/Items` forms
- `/Items/{id}/Similar`, `/Persons`, `/Genres`, `/Studios`, `/Artists`
  and `/Artists/AlbumArtists`
- `/LiveTv/Channels`, `/LiveTv/Programs`, `/LiveTv/Recordings`,
  `/Shows/NextUp` and `/Shows/Upcoming`

A blank `Limit` counts as omitted except on Latest, where it gets 400.
The item list and Latest also require `true` or `false` for `IsPlayed`,
in any case. An item opened by ID ignores both options. A malformed
item ID on these item lookups gets 400. The JSON response names the
parameters in `errors` and gives the problem type, title and status.
Bosh leaves out submitted values and server diagnostics.

Infuse checks `GET /UserViews/GroupingOptions` (also
`/Users/{id}/GroupingOptions`) while opening its home screen. It gets the
profile's movie and show libraries by name and ID. List views never
appear as grouping options. Its library mode checks
`/Plugins` and `/Packages`, which return empty lists, and
`/Library/VirtualFolders`, which returns `403` to signed-in apps.

Tools that offer a choice of libraries (LatestArr) read
`GET /Library/MediaFolders`. Jellyfin reserves that route for administrators.
Bosh lists the libraries the signed-in profile can open, plus its visible
Collections, Box sets and Playlists folders, all sorted by name. It leaves
out disk paths. Libraries a profile hides from Home are still listed here
and in `/UserViews`, so `isHidden=true` finds none.

- **With no `ParentId`** and no `Recursive`, `/Items` lists the profile's
  libraries in its order, then the same list folders as `/UserViews`.
  Only `/UserViews` adds Live TV. Both leave out the empty Playlists folder
  Jellyfin includes at the root. The root returns every folder regardless
  of `StartIndex` and `Limit`. Jellyfin's API
  document says they page it, but Jellyfin itself doesn't. `Ids`,
  `IncludeItemTypes`, `ExcludeItemTypes`, `MediaTypes`, `IsMissing` (`false`
  too) or any of the filters below make it a search of every library, as if `Recursive` were asked, as
  in Jellyfin 12 (Jellyfin 10.11 searches only with `Recursive` or `Ids`).
  `MaxOfficialRating` by itself doesn't, as in Jellyfin. Nor does a filter
  that isn't applied here (`PersonTypes`), or
  what says only how a list is shown (`Fields`, `SortBy`, `Limit`,
  `EnableImageTypes`): an app's home still has its libraries.
- **`MediaTypes`** keeps what is of those types: movies, episodes, playlists
  and channels are `Video`, and shows, seasons, collections and box sets
  `Unknown`. With `Recursive` and no `IncludeItemTypes`, `Video` lists movies
  and episodes, as jellyfin-web asks to play a genre or a library. Names
  Jellyfin doesn't have are ignored. It narrows
  [what a collection, a box set or a playlist holds](#collections-playlists-and-editing)
  too. `/Items/Filters` takes it; `/Items/Latest`,
  `/Items/Filters2`, `/Genres`, `/Studios` and `/UserViews` don't, as in Jellyfin.
- **`ExcludeItemTypes`** leaves movies, shows, seasons, episodes, channels and
  programs out of `/Items` and Continue Watching, and the genres and studios
  of movies or shows out of `/Genres` and `/Studios`, where
  `IncludeItemTypes` isn't given. A program is `Program`, `LiveTvProgram` or
  `TvProgram` in either, and a channel `TvChannel` or `LiveTvChannel`.
- **`StartIndex`** on catalog pages with `IncludeItemTypes=Movie` is the signed
  index the app sent, even past the end. A negative index skips nothing. With `-1` and `Limit=1`
  the first movie comes back with `StartIndex=-1` and the full count. A blank
  or omitted index means zero. A malformed index or one outside the signed
  32-bit range gets 400. Parent-only and mixed lists still accept larger offsets.
  On recursive movie pages,
  `EnableTotalRecordCount=false` makes `TotalRecordCount` the
  number of items on this page, zero past the end. Both `/Items` and
  `/Users/{userId}/Items` honor these options.
- **Filters**: `Genres`, `GenreIds`, `Studios`, `StudioIds`, `Tags`,
  `Years`, `OfficialRatings` (an episode's, else its show's),
  `AudioLanguages` and `SubtitleLanguages` (a track in a copy in a library
  the profile sees; a show's, any episode's; for `SubtitleLanguages`, also a
  subtitle file beside it), `PersonIds` and `Person` (the exact credited
  name, case included), `NameStartsWith`, `NameLessThan`, `NameStartsWithOrGreater` (by
  sort title), `ExcludeItemIds`, `SearchTerm`, `IsMovie` and `IsSeries`, and
  `IsKids`, `IsNews` and `IsSports` set true (a genre that would make a
  guide's program of that kind: "Kids", "Animation", "News", "Sport").
  A double file's episode, one item, is found by its second's title and people
  too, by its files in the libraries looked through. A language is found by any of its codes, two letters or three (`fr`,
  `fre`, `fra`), those withdrawn since among them (`iw` for Hebrew, `in` for
  Indonesian, `mo` and `mol` for Romanian), and whatever region a track or a
  subtitle file is tagged with: `por` finds `pt-BR`, which itself finds only
  that (and `pob` and `pb`, as downloaders tag Brazil's). A track's region joined
  by an underscore (`pt_BR`) is the same as by a hyphen. Languages beyond
  those in `/Localization/Cultures` are found the same way. A code for a group
  of languages finds each of them too: `no` finds Bokmål (`nob`) and Nynorsk
  (`nno`), and `zh` finds Mandarin (`cmn`) and Cantonese (`yue`). One of the
  group's own codes finds that language alone, not tracks tagged with the
  group's, and finds it with the group's code before it too: `yue` finds
  `zh-yue` and `zh-yue-HK`, and `nob` finds `no-nb`. Asked for that way
  (`zh-yue`), it finds the same.
  Names are joined by `|` or the parameter repeated, as Jellyfin takes
  them (a name may hold a comma): Jellyfin's web client joins them by
  `|`, and its Kotlin and Swift SDKs repeat the parameter. A genre asked for by name and by id (or
  as the parent) keeps what has both.
  Watch-state filters (`IsPlayed`, `IsResumable`, `IsFavorite`,
  `Filters=`, with `IsFolder` and `IsNotFolder`) and those below apply to
  what the query found, before it's paged and counted.
- **Filters on what a title has**, as Jellyfin 12 applies them:
  `MaxOfficialRating` and `MinOfficialRating` (a US rating, `PG-13` or
  `TV-14`, or an age, `13`, against the age a title's own rating is for; a
  title with none stays, unless `HasParentalRating=true` asks for only rated
  ones, where Jellyfin keeps it anyway), `HasParentalRating`,
  `MinCommunityRating`, `MinCriticRating` (out of 100), `MinPremiereDate`,
  `MaxPremiereDate` (by the day written), `IsUnaired` (a title with no date
  is neither), `ParentIndexNumber` (episodes, also with no item types),
  `SeriesStatus`, `ImageTypes`, `IsHd`, `Is4K` and `HasSubtitles` (a file's, or any of a
  show's or a season's episodes' that the profile sees; set false,
  `SubtitleLanguages` isn't read). `MinWidth` and `MinHeight` include the
  dimensions asked for. Each looks across the visible files of a movie or
  episode. A show or season doesn't take its episodes' dimensions.
  `HasOverview`, `HasTmdbId`, `HasImdbId` and `HasOfficialRating` test for
  the item's own summary, provider ids and rating text. A show or season
  also matches a rating on an episode the profile sees. `IsLocked` tests
  its metadata refresh lock (`lockdata` in an NFO file). A name or id has
  to be in the catalog. A movie's cast and an episode's own rating
  include those read from [NFO files](scanning.md#sidecars).
  `LocationTypes` narrows the list to virtual items if it includes `Virtual`,
  otherwise to nonvirtual ones, as in Jellyfin 12. All four types together
  leave the list unchanged. This doesn't turn on missing episodes.
- **A channel or a program named by `Ids` or listed by its type** is kept by what
  its item says: `IsMovie`, `IsSeries`, `IsNews`, `IsKids` and `IsSports` by
  the guide's flags, `Genres`, `Years` and `OfficialRatings` by the guide's
  own, `ParentIndexNumber` by its season, `ImageTypes` by its picture,
  `IsFavorite`, `IsPlayed`, `IsResumable` and `Filters` by its user data,
  `NameStartsWith`, `NameStartsWithOrGreater` and `NameLessThan` by its sort
  name (below), and `MaxOfficialRating`, `MinOfficialRating` and
  `HasParentalRating` by its age rating, read as one of the server's country.
  A rating that can't be read is none, and stays within any limit, as a
  title's does. A channel is none of these kinds, is never watched, and has no
  genre, year, rating or season; only a channel is a favorite. What only
  titles have (a person, a studio, a label, a language, a date) keeps neither,
  nor does a `ParentId` other than the Live TV view's (a blank one, as Roku's app
  sends, asks nothing). This only narrows what
  the profile's own limits leave.
- **Sort names in Live TV** are made as Jellyfin's are. A program's is its
  title's, as a movie's is: "The Great Escape" is under G. A channel's is its
  number, a hyphen, then its name, so `NameStartsWith=B` finds none, with a
  number or without, as in Jellyfin. `NameStartsWith=1` finds channels 1 and 12,
  and `NameLessThan=200` those before 200, as in Jellyfin's development version
  (10.11 compares the number with zeros before it).
- **`SortBy` for Live TV**: its sorts that Live TV has apply in turn (the first
  two, of programs), with a `SearchTerm` too, as for titles. Channels have
  `SortName` and `AirTime` (the sort name above, so by number), `Name`,
  `DatePlayed` (as far back as Recently watched goes), `IsFavoriteOrLiked`,
  `DateCreated` and `Random`. Programs have `StartDate`, `SortName`, `AirTime`
  and `Name` (the title's sort name), `PremiereDate` (else the year),
  `ProductionYear`, `Runtime`, `ParentIndexNumber` and `IndexNumber`; no app is
  known to shuffle them. What has no such value comes first, or last when
  descending. What's alike, and a list with no sort Live TV has, comes in Bosh's
  own order: channels in Group order, programs by when they start. Jellyfin
  instead puts the nearest matches of a search first, and what's alike by sort
  name.
- **A filter never lists everything because it can't be met.**
  `HasTrailer`, `HasSpecialFeature`, `HasThemeSong`, `HasThemeVideo`, `Is3D`
  and `IsPlaceHolder` set true, `VideoTypes` without `VideoFile`,
  `ArtistIds`, `AlbumArtistIds`, `ContributingArtistIds`, `AlbumIds`,
  `Artists` and `Albums` find nothing, as the catalog has none of these, and
  so does a number or a date that can't be read. An age rating nobody knows as a limit is the
  strictest one. Empty values, and flags set to
  what every title here is (`IsPlaceHolder=false`, `HasTrailer=false`,
  `ExcludeLocationTypes=Virtual`), change nothing. These filters are still
  ignored: `PersonTypes`, `HasTvdbId`, `IndexNumber`, `MinDateLastSaved`,
  `MinDateLastSavedForUser`, `MaxWidth` and `MaxHeight`.
- **Tags** on an item are public tags from the movie's NFO. The `Tags`
  filter and both filter lists also include labels for profiles that
  can see them (administrators, main profiles and nonmembers). A tag
  matches a whole name, [ignoring case](catalog.md#names-alike). Labels
  still match with SQLite's ASCII case comparison. A public tag with the
  same name as a private label never exposes other items with that label.
- **Genre and studio ids** are keyed hashes of their names, so the same
  name has the same id everywhere and a `GenreIds` filter or a genre as
  `ParentId` finds it again. The case of a letter makes no difference, in
  any alphabet: "École" and "école" are one, by name (`Genres`, `Studios`)
  as by id.
- **Sorts**: `SortName`, `ProductionYear`, `PremiereDate`, `DateCreated`,
  `CommunityRating` (the audience rating), `CriticRating`, `Runtime`,
  `PlayCount`, `DatePlayed`, `IsPlayed`, `IsUnplayed`, `OfficialRating`
  (by the age it's for), `Studio`, `IsFolder`, `IsFavoriteOrLiked`,
  `ParentIndexNumber`, `IndexNumber`, and `Random`. Another is skipped.
  `SortBy`'s sorts apply in turn, the first four and a shuffle, each in its own
  `SortOrder` (else the first's), in a library, by `Ids`, and in a
  collection, a box set or a playlist. What's alike by all of them comes by
  name, ascending whichever way they go, as in Jellyfin; inside a
  collection, a box set or a playlist, in the list's own order.
  A show's or a season's `DateCreated`, and its place by it, go by the
  newest episode the profile sees; with none it sees, it has no date.
  `PlayCount` and `DatePlayed` sort by the count and `LastPlayedDate` the
  app reads, before paging. A direct write keeps its full count and 100 ns
  precision even without `Played`. An absent date comes first ascending,
  last descending. Without a direct write the date includes the latest
  resume point. Shows and seasons without their own play data sort by the
  episodes the profile sees. `IsPlayed` always uses those episodes.
  `ParentIndexNumber`, `IndexNumber` and `AiredEpisodeOrder` are one sort
  here, a season's number then an episode's, in the direction of the first
  asked. Specials come first, as Jellyfin has those without
  `AirsBeforeSeasonNumber` and the like.
  `Random` is a shuffle kept for the token and what it asks: a page past
  the first follows the same order, whatever else the app shuffles
  meanwhile, so paging doesn't repeat titles, nor does asking again with
  what's been shown in `ExcludeItemIds`, as Swiftfin's shuffle does. Each
  title's place in it is its own (a hash of the seed and its id), so
  titles left out or newly kept don't move the rest; and `ExcludeItemIds`
  leaves out only what comes after `StartIndex`, so an app that pages by
  both neither repeats nor skips a title.
- **`/Items/Filters`** lists genres, tags, years and age ratings for a
  library named by `ParentId`. Without it the lists are empty.
  **`/Items/Filters2`** lists genres and tags across libraries when no
  parent is given. With `IncludeItemTypes` it also lists audio and subtitle
  languages, named in English, each once across codes and regions.
  Both routes list only what the profile sees in the requested libraries
  and item types. An audio track with a missing, empty or `und` language
  adds `Undetermined (und)` with value `und`. Selecting `AudioLanguages=und`
  finds a title with such a track, even alongside a tagged one. A video
  with no audio doesn't match. Naming a hidden library gives no choices
  and no titles.
- **Fields**: `Genres` and `GenreItems`, `Studios`, `Tags`, `People` (with their
  ids, roles and photos' tags), `Taglines`, `OfficialRating` and
  `CommunityRating`, as `Fields` asks. An item opened by id has them all.
  On lists of titles, `EnableUserData=false` omits `UserData` and
  `EnableImages=false` omits image tags, including empty maps and arrays.
  Neither option changes filtering or sorting.
- **Genres and studios**: `/Genres` and `/Studios` list those of what the
  profile sees within the `ParentId` (a library, or every one) and
  `IncludeItemTypes` or `ExcludeItemTypes`, by name, each once whatever its case, narrowed by
  `SearchTerm`, `NameStartsWith`, `NameStartsWithOrGreater` and
  `NameLessThan`. An episode's are its show's. One opens by its id as a
  `Genre` or `Studio` item, as jellyfin-web opens it to name the page of
  its titles, and one in nothing the profile sees isn't there. None are
  favorites or rated. `/Artists` and `/Artists/AlbumArtists` return no items
  and a zero total. They report and validate `StartIndex` as movie pages do.
- **Where a title is**: `/Items/{id}/Ancestors` gives an episode's season
  and show, or a season's show, then the library: the first in the
  profile's order that holds it (its show, for an episode with no file).
  `/Items/{id}/Collections` gives the collections put together by hand and
  the box set a title is in, as the profile sees them. Adding a title to a
  list leaves its ancestors alone. For a collection, box set or playlist
  the profile can open, `Ancestors` gives the view named by its `ParentId`.
  A view has no ancestors. Bosh stops at the last folder the app can open,
  omitting Jellyfin's `UserRootFolder` and `AggregateFolder`. Collections
  are empty for anything but a visible title.
- **People**: `/Persons?searchTerm=` finds the people credited in works
  the profile sees; a person opens as a `Person` item, with their photo,
  and `PersonIds` lists their films and shows. A person in nothing the
  profile sees isn't there.
- **`/Items/{id}/Similar`**: works of the same kind in the item's
  libraries, ranked as More like this is
  ([catalog.md](catalog.md#more-like-this)), with a film's box set
  first: then TMDB's recommendations and similar titles that are here,
  then what they share (a collection, a director or creator, the first
  five of the cast, genres, years near). `Limit=0` gives none, and a total
  of none, as in Jellyfin.
- **Search** by `IncludeItemTypes`, as Swiftfin searches each type: movies,
  shows, episodes, and (for profiles that watch Live TV) channels and programs;
  `BoxSet` finds collections and box sets, and `Playlist` the profile's
  playlists, by name. A list's name is read as a title is: "amelie lete" finds
  a playlist called "Amélie & l’été". Programs are those on now or later, on every channel the
  profile lists. A list of them that asks for more than their kinds and names
  looks through the first 20,000 found by those, in the order asked for. With no
  `SearchTerm`, every channel or program is listed, as Roku's channel grid and
  guide and Jellyfin web's favorite channels ask, at most 2,000 to an answer.
- **A search lists the nearest names first**: the whole name, then its start,
  then a word of it onwards, then the rest, as the catalog's search ranks them
  ([catalog.md](catalog.md#search)), by any of a title's names. Of those as
  near, movies and shows come before seasons and episodes, so a show's many
  episodes don't fill the hundred places Roku's app reads. Then come the first
  three of `SortBy`'s sorts, and then the name. A shuffle shuffles what's as
  near. What a collection, a box set or a playlist holds keeps the list's own
  order where it's as near, and titles named by `Ids` with no `SortBy` keep the
  order asked.
  - Jellyfin 12 does the same with an exact name, a start, a whole word and the
    rest (`SqlSearchProvider`, `OrderMapper.MapSearchRelevanceOrder`), its
    sorts after that (`BaseItemRepository.ApplyOrder`), without telling the
    types apart. Its `/Items` drops `SortBy` where its search provider answers
    (`ItemsController`); Bosh keeps it for what's as near.
  - Channels and programs keep [their own order](#browsing), and people come by
    their credits.
- **A search for several types at once**, titles with `BoxSet`, `Playlist` or
  `TvChannel`, finds each of them, as Roku's app asks (movies, shows, episodes
  and music) and jellyfin-web (those, photos and books). It's paged and counted
  as one list, which apps sort into rows by type.
  - Each hundred places hold 70 titles, then 10 collections and box sets, 10
    playlists and 10 channels. Places one type can't fill go to the others in
    the same order. Roku's app reads only the first hundred, so each type has
    room however many titles are found. The order is the same whatever `Limit`
    asks, so pages neither repeat nor skip one. Jellyfin divides nothing: its
    nearest matches come first, whatever their type.
  - Each type is found, filtered and sorted as in a search for it alone. In a
    library (`ParentId`) that's its titles and collections, with no box sets or
    playlists.
  - Shuffled, all of them follow one shuffle. On a page past the first,
    something in `ExcludeItemIds` that the app hasn't shown keeps its place:
    it's left out, the page is that much shorter, and the total still counts
    it.
  - When the collections, box sets, playlists or channels can't be read, the
    server logs a warning and answers with the rest.
- **Live TV with other types** is otherwise left out: with no `SearchTerm`,
  `IncludeItemTypes=Movie,TvChannel` finds the movies alone, programs come with
  no other type, and a request with no types finds no Live TV, though Jellyfin
  has them in each. `Limit=0` gives none and the total.
  `EnableTotalRecordCount=false` spares counting programs: the total is then
  those up to the page's last.
- **Extras and themes**. For an item the profile sees, `SpecialFeatures`
  and `LocalTrailers` return empty arrays and `Intros` an empty page.
  `ThemeMedia` has three empty pages. `ThemeVideosResult` and
  `ThemeSongsResult` give the item's ID as `OwnerId`. The owner of
  `SoundtrackSongsResult` is the all-zero ID. These routes and
  `Ancestors` return the same JSON 404 for a missing item and one the
  profile can't see, including on the older routes that name the user.
- **Not yet**: the catalog has no extras or trailers, including
  `RemoteTrailers`.
  `IsKids`, `IsNews` and `IsSports` set false keep every work (a guide's
  programs and recordings leave that kind out).
- **`/Localization/Cultures`** lists the catalog's 183 languages with a
  current two-letter code, named in English. The primary three-letter
  code is the ISO 639-2 terminology code. The list of codes gives it
  first, then the bibliographic code if different (`fra`, `fre`). Apps can
  [set either](#settings-apps-save). The list has no separate regional
  choices or languages with only a three-letter code.

## Pictures

`/Items/{id}/Images/{type}` and `/Items/{id}/Images/{type}/0` (a work's,
a person's, a channel's logo), `/Persons/{name}/Images/Primary`,
`/UserImage` and `/Users/{id}/Images/Primary` come at the size asked
for, resized by the server ([practices.md](practices.md#rust),
`metadata::resize`), as Jellyfin's apps ask for them a screen's worth at
a time and full-size pictures are slow on an Apple TV.

- **Sizes are bounds.** Bosh fits the whole picture within every positive
  `maxWidth`, `maxHeight`, `width` and `height`. It rounds both sides to
  the nearest pixel from the same scale, at least one pixel each. A
  640×960 poster at `maxHeight=280` comes back at 187×280, even with
  `maxWidth=480`. With `width=240&height=240` it comes back at 160×240.
  Bosh keeps the shape even where Jellyfin would stretch the picture,
  and bounds profile pictures too. It never enlarges a picture. With
  no size or blur requested, or when it already fits and needs no blur,
  the server sends the stored file, whatever format the app asks for.
- **Filling a box.** `fillWidth` and `fillHeight` ask for enough to cover
  that box, within the bounds above. With no bounds, Bosh rounds the
  width up as it does for its own client, to 160, 240, 320, 400, 480,
  600, 720, 900, 1080, 1280, 1600, 1920, 2560 or 3840, or the original
  width. JPEG `quality` rounds to 60, 75 or 90 (90 by default) and
  `blur` to 5, 10, 20 or 40 pixels.
- **Formats**: a JPEG, or a PNG for a picture with see-through parts (a
  logo); `format=png` or `format=jpg` asks for one (a see-through picture
  as a JPEG is laid on black). WebP isn't written: only its lossless form
  can be in Rust, and it's larger than a JPEG, so `format=webp` gets a
  JPEG or PNG, its `Content-Type` saying which.
- **`blur`** is done (on the resized picture, cheaply).
  **`cropWhitespace`**, `backgroundColor`, `foregroundLayer`,
  `percentPlayed`, `unplayedCount` and `addPlayedIndicator` are taken and
  left alone.
- **Caching**, as the API serves pictures: asked for with its current
  `tag`, a picture is `Cache-Control: private, max-age=31536000,
  immutable` (a changed picture has a new tag); without it, or with an
  old one, `private, no-cache`, checked each time. Its `ETag` names the
  picture and what was asked of it, including whether the size is a
  strict bound. GET and HEAD check access before answering a matching
  `If-None-Match` with `304`. Replacing a picture changes its tag and
  validator. A cached file already on a device may outlive access.
  A missing or damaged blob returns `404` and Bosh fetches it again
  ([catalog.md](catalog.md#artwork)). A picture with no tag of its own (a
  channel's logo) is kept a day.
- **Bounded work**: at most two pictures are resized at once, on the
  processor pool. A picture's size is read from its header first, not
  behind the pool's work, so a copy already made doesn't wait for other
  pictures' resizes. Bosh finds a cached copy asked for by width alone
  (`maxWidth`, `width`, `fillWidth`) without reading the header. For other
  cached sizes it keeps the original dimensions on disk beside the copies.
  After a restart it can serve these copies without reading the picture
  itself. A size on the disk that's damaged, or isn't that
  picture's, is read from the picture again. A picture
  over 24 million pixels (or 16,384 on a side) is served as it's stored,
  never decoded; one that can't be decoded, or whose decoder fails on it,
  is served as stored too, and isn't tried again at that size until the
  server next starts. Reading a header takes at most a few times the
  picture's own size in memory (a PNG's color profile and text are left
  out, as they aren't used); a JPEG whose header is made to take
  long to read is served as it's stored. So is a lossless WebP whose
  decoder would hold more than 64 MiB for its code tables, which are
  counted before it's decoded (an ordinary one needs a few MiB), a still
  WebP with an animation's frame in it (nothing writes one), and
  one whose resize would hold more than 192 MiB at once, the decoded
  picture and every copy made of it counted (a 16-bit picture near the
  cap): a picture is made smaller as it's stored and turned as its EXIF
  says after, so it's never turned at full size. Pictures not in the
  blob store (a profile's, a channel's logo) are hashed two at a time.
  Bosh shares [the 1 GiB cache](ops.md#clean-up) with its own API.
  For strict bounds it keeps copies at the widths above plus 200, 280,
  300, 360 and 500. When rounding the width alone would change the
  height, that height must be in the same set instead and both sides
  identify the copy. Other sizes are made on request without keeping a
  file for each possible size. A poster's or still's card widths are
  made as it's fetched ([catalog.md](catalog.md#artwork)).
- **By name**: `/Persons/{name}/Images/Primary` (and `/Primary/0`) is the
  photo of someone credited in something the profile sees, by their name
  exactly as Bosh gives it. Of several people with the name, it's the one
  with a photo in the most such titles. A name nobody has, someone credited only in what the profile
  can't see, someone without a photo and any request without a token are
  all the same `404`, so guessing names finds out nothing.
  `/Genres/{name}/Images`, `/Studios/{name}/Images` and the like are `404`
  too: genres and studios have no pictures.

### Moonbase messages and avatars

Bosh keeps `messagesSupported` and `avatarsSupported` false independently.
These reads return 404 even
for a signed-in administrator.

- `GET /Moonfin/Messages`. Bosh has no announcements for this feed.
  [Notifications](notifications.md) belong to a profile and
  [player messages](#sessions-and-remote-control) go to one session.
  Neither produces a message or a message event on the settings stream.
  Reconnecting or changing profiles gives no access to an inbox.
- `GET /Moonfin/Avatars`, `/Moonfin/Avatars/{id}` and its `/Thumb` and
  `/Base64` variants. Bosh has no public pack. A profile ID or picture tag
  can't select a public image. [Profile pictures](#profiles-and-users)
  keep their own access rules. Moonfin's `POST /Users/{id}/Images/Primary`
  returns 405 and leaves the picture unchanged.

See the [plugin and released client checks](../docs/moonbase.md#messages-and-avatars-on-bosh).

### Libraries' covers

A movie or show library has a `Primary` picture, 16:9 as in Jellyfin: three
of its posters side by side ([catalog.md](catalog.md#a-librarys-cover)).

- **Where it's listed**: `ImageTags.Primary` and `PrimaryImageAspectRatio`
  wherever the library is an item: `/UserViews`, `/Library/MediaFolders`,
  `/Items` with no parent, `/Items/{id}` and a title's `Ancestors`. If the
  covers can't be read, the libraries are listed without them.
- **`Primary` alone**, as in Jellyfin: any other picture is `404`, and has no tag to
  ask by. It comes at the size and format asked for, as any picture.
- **The same whoever asks**, so it needs no token: who is shown the library, and
  what they may all see, is worked out at each request, and limits changed
  since count at once. With a token whose profile doesn't see the library it's
  `404`.
- **Its tag** is keyed as a collection's is, and changes only when the cover
  does. Unlike a collection's, an old tag opens the cover as it is now, never
  the old one, so an address from before a limit was set shows nothing that
  limit hides.
- **None** for a library with no poster to show, or with none that all of
  those profiles may see: no tag, `404`, and the app draws its own icon.
- **The other views** (Collections, Box sets, Playlists and Live TV) have no picture.
- **How Jellyfin differs**: it draws one 960×540 picture for a library, from
  the backdrop of a title picked at random, darkened, with the library's name
  in large letters, and draws it again after a week. It draws one for
  Collections and Playlists too.

## Moonfin metadata

A signed-in app can read the [ten TMDB routes](../docs/moonfin-settings.md#jf29-metadata)
under `/Moonfin/Tmdb/`. The server uses its open metadata connection. It
never supplies the key to the app. Ping advertises reviews and person
links when the profile sees titles. Details and thumbs for outside titles
require [discovery access](automation.md#titles-that-arent-here) and a library
that takes requests. Thumbs also require the picture store. With no open
connection, a refused key or a rate limit, all five flags are false.
A network failure also hides them for 20 seconds.
`tmdbAvailable` requires [both kinds of chart](#moonfin-external-rows).
Core 3.2.0 requires this flag as well as the Thumb flag for titled pictures.

- `GET Details` returns an object with the overview, score, genres, runtime in
  ticks, image paths and trailer link where known. `GET Thumb` serves a wide
  picture, preferring one in the server’s language. Both take `type`
  (movie or tv) and `tmdbId`, or `imdbId` if the TMDB ID is absent.
  Bosh checks a local match before asking the provider and checks the
  resolved TMDB ID too. A hidden match never becomes an outside title.
  Outside previews require the whole catalog, permission to request and a
  destination for that kind. As in Search everywhere, adult titles and
  results without a title stay out. Previews add nothing to the library.
- `GET NextEpisode`, `GET EpisodeRating` and `GET SeasonRatings` take a
  local show’s `tmdbId`. The ratings take `season` (0 for specials) and
  the single rating also takes `episode`. Only episodes the profile can
  see qualify, including upcoming episodes. Missing scores stay out.
- `GET Reviews` and `GET ProductionCompanies` take a local title’s `type`
  and `tmdbId`. Reviews take an optional language such as `fr-CA` and
  retry in English on an empty non-English page. `GET PersonLinks` needs
  a `tmdbId` credited on a visible work. Opening a visible person returns
  this ID in `ProviderIds.Tmdb` where known. `GET StudioLogos` lists cached
  company logos from visible titles whose credits this profile requested.
  `GET StudioImage/{id}` serves the PNG
  only while the company still has such a source.

JSON reads other than Details include `success: true` on success.
Invalid parameters give 400, an invalid session 401, and hidden or
unknown items 404. Provider throttling gives 429, unreadable data 502
and connection failures 503. The app can omit the extra information.
Bosh checks access again after provider calls, including on cache hits.
Image requests accept the Jellyfin token in the query. Replies are private
and never redirect the token. Apps can fetch public artwork from TMDB
using the returned paths and logo URLs.

## Moonfin external rows

`GET /Moonfin/CustomRows/Items` takes a signed-in profile, `source`,
`type`, `params` (a JSON object of strings), optional `language` and
`refresh` (true or false). The [release map](../docs/moonfin-settings.md#jf31-rows-and-recommendations)
lists the supported TMDB choices. The server builds each request from
[fixed presets](../crates/metadata-tmdb/src/extras/rows.rs).

- `tmdb_chart` takes one of 14 paths and empty parameters. `tmdb_discover`
  takes one of ten names. Only digital releases and the six streaming
  services take an optional two-letter region (default US). A service
  combines movie and TV results by popularity. Digital releases cover
  today and the previous 60 days in UTC.
- `tmdb` takes `user_list` or `movie_collection` and a single `id`, a
  positive decimal string of up to 18 digits without leading zeros.
  Bosh reads at most 25 pages of a list and returns at most 500 titles.
  Unsupported sources, malformed parameters and unknown paths give 400.
  Authentication and provider errors follow [metadata](#moonfin-metadata).
- The reply contains `success: true` and `items`. Each movie or series has
  a name and `providerIds.Tmdb`. These IDs do not identify Bosh items.
  Bosh skips adult titles, people, malformed entries, duplicates of the
  same kind and hidden matches. A profile needs unrestricted discovery
  and a request destination for each kind shown. If none qualify Bosh
  returns an empty list. Access is checked again after provider calls
  and on cache hits. Refresh bypasses the hour-long cache and replaces
  the answer for that connection, profile, row, region and language.
- Ping advertises `tmdbAvailable` only with a working connection and both
  movie and TV discovery. `discoverChartsSupported` stays false because
  it would also offer JustWatch to a client with a personal MDBList key.
  Core can still ask for plain charts with a local TMDB key. The server
  uses only its own connection for all these requests.
- A saved `homeSections` entry for a custom list has kind `pluginDynamic`,
  type `none`, source and server `custom`, and a unique `custom_row_` ID
  ending in 1–19 digits. Bosh rebuilds the encoded definition (up to
  2 KiB) from the list reference and known sort and rating choices. It
  generates a label from the kind and number. Enabled custom sections
  contribute `none` in the derived legacy order. A legacy order alone
  cannot define one. Custom `homeRowTypes` keys and `mediaBarExternalLists`
  IDs must match accepted sections after merging partial saves and
  inheriting the global layout. A media bar selection consisting entirely
  of missing custom IDs gives 400. A saved choice grants no access to the row.

## Moonbase similar titles and download progress

These reads require a live Jellyfin sign-in (401 otherwise). A different
`userId`, even a second one or one sent by an administrator, gives 404.
[Discovery](#moonbase-settings) advertises similar titles.

- `GET /Moonfin/Items/{id}/Similar` returns `Items` and their
  `TotalRecordCount`. Movies and series use [More like this](catalog.md#more-like-this)
  with box set films first. The catalog checks the source and results
  against the caller's current libraries, age and label restrictions.
  Missing and hidden sources both give 404. A visible work with no matches
  or of another kind gives an empty list. Cards omit media sources and
  paths, even with `Fields`.
- A missing, blank or nonpositive `limit` means 20, as in Moonbase.
  The catalog ranks at most 60. Repeated `excludeItemIds` omit those
  titles from that ranking before the response limit and count. An
  invalid item ID or a limit outside signed 32-bit integers gives 400.
  Core asks for 20 on More Like This and 100 on Since You Watched.
  It can score locally if the result is empty. Its online mode calls
  other services directly, outside Bosh’s access checks.
- `GET /Moonfin/Transcodes/Mine` lists running [download conversions](#downloads)
  for this sign-in and device. A row carries the exact `PlaySessionId`.
  The app matches it every four seconds. With a known duration, Bosh
  includes `RuntimeTicks`. Once the encoder reports progress it adds
  `CompletionPercentage` and the corresponding `PositionTicks`. Both
  times use 100 ns ticks. After at least one more percentage point and
  measurable elapsed time, `StartTime` gives the first sample's UTC time.
  Moonfin estimates time left from that clock. Unknown duration gives
  just the ID. The app waits on an empty list and stops polling on error.
- Queued, finished, canceled, interrupted and failed jobs have no row.
  A cached file needs no conversion. Playback and Bosh device downloads
  never appear. Supplying a job or device ID grants no access. There are
  no paths, job controls or administrator exceptions.

See the [paired checks](../docs/moonbase.md#similar-titles-and-download-progress-on-bosh)
for the released client's fallbacks.

## Playing

`/Items/{id}/PlaybackInfo` is the server's playback decision
([playback.md](playback.md)):

- For movies, episodes and channels, GET reads the first `userId` in the
  query. POST also reads `UserId` in the body. Names ignore case. A blank
  query value leaves the choice to the body. Any other value wins, even
  the zero UUID, which means the signed-in profile. No ID or a null body
  field also means that profile. The last body field wins, but every
  occurrence must be a valid ID or null, even with a query ID. An empty
  body string for the ID, a wrong type or an invalid ID gives 400.
- A member naming another profile gets 403, even for an unknown ID.
  An administrator may ask about another profile. Bosh checks that
  profile’s library, rating, label and channel limits and permits movie
  conversion only when that profile allows it. A missing profile or a
  hidden item gives 404. Rejections happen before tuning or replacing a
  play. The sign-in still owns the device, session, stream allowance,
  track choices and progress. Asking about a profile grants no control
  of its sessions. See the [comparison](../docs/jellyfin-comparison.md#playback-profiles)
  for differences from Jellyfin.
- On a movie or episode, a query parameter overrides the same option
  in the POST body. An app can retry with a different track or turn off
  direct play while sending its original body. A `MediaSourceId` the
  sign-in can't match to a copy of the title returns `NoCompatibleStream`
  with no sources and starts no play. The title's own id still means
  no particular copy, as some apps send it for the first source.
- The app's `DeviceProfile` becomes a device profile: `DirectPlayProfiles`
  as what it plays, its first HLS `TranscodingProfile` as what it takes
  converted, its codec profiles as limits (profiles, levels, bit depth,
  size, dynamic ranges, applied as their conditions say, but a width and
  height together hold either way round, as
  [playback.md](playback.md#device-profiles) says). A video's audio
  channels: a limit for every codec is the output's; a codec's own
  (`VideoAudio` for `aac`, `AudioChannels` at most 2) is kept for that
  codec, so "AAC 2, AC-3 6" converts 5.1 AAC rather than playing it with
  no sound, as a Roku does (one for some files only, a `Container` or
  `ApplyConditions`, is taken for every file and track: a needless
  conversion, or one in fewer channels, beats no sound), and once every
  codec it decodes has one, the largest is the output's. The HLS
  profile's `AudioCodec` is what its streams take: a track is copied into
  one only in a codec it names (AAC always), and sound is converted to
  E-AC-3 or AC-3 only where it names them, AAC else (names the server
  doesn't know alone are taken as AAC); of as many channels, the first it names, as
  Jellyfin converts to the first. An app may decode AC-3 in a file and
  take only AAC in its streams. So a Roku that takes AC-3 in its streams
  gets AC-3 5.1 for DTS 5.1, rather than stereo AAC
  ([playback.md](playback.md#how-a-copy-plays)). An app that sends
  no profile (players built on mpv or ExoPlayer) is taken to play files as
  they are. An app with direct-play profiles alone gets
  `SupportsTranscoding: false`. The device profile's `MaxStreamingBitrate`
  applies unless the play request gives its own.
- `MaxStreamingBitrate`, `MaxHeight` and `MaxWidth`, `StartTimeTicks`,
  `AudioStreamIndex` and `SubtitleStreamIndex` apply. As a play of the
  work starts (the sign-in has none of it going on: none, or one the app
  reported stopped), an `AudioStreamIndex`
  that's the copy's `DefaultAudioStreamIndex` in a listing (the copy
  named, else the first), which apps send back unchosen, is taken as
  none asked; one sent while the work plays is the person's pick: listings know nothing of the device,
  so the server chooses for it, a track of the profile's language it
  plays as it is before one converted, and gives that as the answer's
  `DefaultAudioStreamIndex`. `AllowVideoStreamCopy=false` and `AllowAudioStreamCopy=false`,
  which apps send when they retry after an error, are honored and written
  into the `TranscodingUrl`, where jellyfin-web looks for them: the video
  is converted, to H.264 where the app plays it (it may have failed on
  HEVC) unless that would lose HDR the app shows, which stays HEVC Main 10,
  and the sound is converted to AAC, never its own codec again nor the
  E-AC-3 or AC-3 it may have failed on. As in Jellyfin, whether the file plays as it is stays up to
  `EnableDirectPlay`, though `AllowVideoStreamCopy=false` rules it out too.
- What plays as it is gets `SupportsDirectPlay`; the rest gets a
  `TranscodingUrl` to the session's HLS stream from the transcoder,
  `/videos/{id}/hls1/{key}/master.m3u8` (the key names the session, and
  opens it without a token), its multivariant playlist naming what it
  carries. `TranscodingContainer` describes the actual segments, `ts`
  for MPEG-TS and `mp4` for fragmented MP4. The original `Container`
  stays a single name, such as `mp4`, even where Jellyfin lists all of
  the probe's aliases. Jellyfin's own `/Videos/{id}/master.m3u8`, which starts a
  conversion from its query, isn't served: apps open the `TranscodingUrl`
  they're given.
- `DELETE /Videos/ActiveEncodings` requires both `deviceId` and
  `playSessionId` in the query. A missing or blank value gets 400.
  Otherwise it answers 204, even on a retry or for an unknown job.
  Bosh ends only the HLS stream that the same sign-in and profile
  opened for that device and play session. The device is the one named
  in the app's header at `PlaybackInfo`, or the sign-in's device if
  omitted. A cast receiver can use the sender's token with its own
  device id. A device named in the DELETE header must match too.
  Direct play and other players keep going.
  The transcoder stops the workers and removes the stream's temporary
  files right away. The old HLS stream returns 404. Cancellation saves
  no position and marks nothing watched. A concurrent stop or a later
  progress report still counts for that viewing ([Watch state](#watch-state)).
  Jellyfin 12.4 matches by play session alone and can serve the playlist
  again from the same address.
- HDR stays HDR where the profile shows the range, else is tone mapped;
  Dolby Vision is kept where the app lists `DOVI` profiles, else plays as
  its base layer or is converted, as Pley does.
- A play carries the address the app asks from (behind a named proxy,
  the app's own, [remote.md](remote.md#named-proxies)), as the web's
  plays do: Activity tells it at home or away, and the network it plays
  on is remembered by it. A file opened without a token (by its media
  source's id) carries the address that opened it.
- Files play with ranges at `/Videos/{id}/stream`, `/Audio/{id}/stream` and
  `/Audio/{id}/universal`; `/Items/{id}/Download` hands over a file as it
  is, where the profile may download on the app's device
  ([Downloads](#downloads)). For these originals GET and HEAD accept one byte range,
  including open and suffix ranges. An unsatisfiable range gets 416
  with `Content-Range: bytes */{size}`, the file's type, `Accept-Ranges: bytes`
  and length zero. HEAD also works on downloads and both subtitle paths,
  where Jellyfin allows only GET.
- **Subtitles** are the session's ([playback.md](playback.md#subtitles)):
  the track `SubtitleStreamIndex` names (`-1`, none; left out, the
  server's choice, given back as `DefaultSubtitleStreamIndex`, so the
  app shows it as chosen) shows as
  playback decides for the profile's `SubtitleProfiles`. An item's media
  sources give the person's as their `DefaultSubtitleStreamIndex`: the
  profile's for the work, else the track its subtitle setting finds, as
  `DefaultAudioStreamIndex` gives the audio. A forced or flagged track
  isn't given there: apps send it back as asked for, which would make it
  a choice. One `PlaybackInfo` gave (the play's, as the server's choice)
  and the app sends back while that play goes on, in the same copy (or
  none named), is taken as none asked, so it's found again as the file's
  over the audio asked now; so is it when a direct play is started
  again. Each track's
  `DeliveryMethod` says how it comes: the one that shows `Embed` (from the
  file played as it is), `External` (beside the stream, as WebVTT at its
  `DeliveryUrl`, `/Videos/{id}/{mediaSourceId}/Subtitles/{index}/0/Stream.vtt`,
  which the media source's id opens without a token; `Stream.srt` and
  `Stream.ass` give them as SubRip and ASS, and a place other than `0`
  (or `startPositionTicks`, which overrides the place in the path)
  gives them from there, as Jellyfin does: cues
  over before it left out, the rest moved back by it unless
  `copyTimestamps=true`. While the transcoder reads a track out, the cues
  read so far come first and the rest follow in the same answer, as apps
  load the file once; the transcoder is asked only for what follows the
  cues already sent. A copy of several parts has its parts' read one after
  the other, each moved to where it starts, so a part's cues follow once
  the part before has all been read; a part whose subtitles can't be read
  for now is read again until the play has passed it, then passed over so
  the next parts' come (waiting up to four hours, apart from the hour an
  answer otherwise reads for at most); SubRip has no escapes, so every `<` and `{` of
  the cues' text (an escaped `&lt;`, or a brace) is written with a word
  joiner after it and shows as text, not a tag), `Hls` (named in the
  stream's playlist, below) or `Encode` (drawn in). The copy's other text
  tracks come beside the stream the same way, `External` at their own
  `DeliveryUrl` or `Hls`, so the player switches to one without asking
  again, unless the one that shows is drawn in (it would show with them).
  The rest are `Embed` where the player shows them from the file it plays,
  else `Encode`, so the app asks `PlaybackInfo` again with the track, as
  every app does for subtitles drawn in, where the transcoder could send
  them beside the stream or draw them in for the profile's limits, or
  `Drop` where nothing could show them. A profile's `Embed` formats are
  what it shows from the file, `External` WebVTT says it takes text beside
  the stream, and `Hls` WebVTT (AVPlayer's) that it shows text only as the
  stream's playlist names it: text chosen there makes the play a stream
  (copied where it can be), and the session's playlist (its
  `TranscodingUrl`) names each text track as a subtitle rendition,
  `subtitles-{index}.m3u8` at the same keyed address, a playlist of one
  segment, `subtitles-{index}.vtt`, the track's WebVTT as `Stream.vtt` gives
  it. Only the one chosen is `DEFAULT` and `AUTOSELECT`, so the player
  picks none by itself. Subtitle files beside a video are tracks of its media source
  (`IsExternal`), numbered as playback numbers them. An app that sends no
  profile is taken to show every format from the file, and WebVTT beside
  it.
- **`/Playback/BitrateTest?size=`**, which Swiftfin times before each play
  with its bitrate on Auto, needs a token. Omit `size` for 102,400 bytes.
  The first value must be a whole number from 1 to 100,000,000. A blank,
  invalid or out-of-range value gives 400 with an error for `size`.
  Bosh sends exactly the requested number of bytes up to 10,000,000
  and reports that length in `Content-Length`. Jellyfin 12.4 sends the
  whole buffer it rents, 131,072 bytes by default and 128 for `size=100`
  in the [comparison](../docs/jellyfin-comparison.md#server-responses).
- **`/MediaSegments/{itemId}`** gives a work's intro and credits markers
  ([playback.md](playback.md#progress-and-markers)) as Jellyfin's
  `MediaSegmentDto`s in a `QueryResult`: `Id` (the same while the marker
  is), `ItemId`, `Type` (`Intro` for an intro, `Outro` for the credits),
  `StartTicks` and `EndTicks`, of the copy the app plays (its latest play
  of the work), else the first. `includeSegmentTypes` keeps only the
  types named, repeated or joined by commas; unnamed, every type comes,
  as Swiftfin asks. Anything else (a channel, a work the profile doesn't
  see, no such item) has none, an empty list, as an item without
  segments has in Jellyfin: a live channel's play isn't failed for it,
  and nothing says whether a hidden work is there. Swiftfin offers to skip both by
  default. A report past the credits marks the work watched, as one past
  90 % does.
- **Copies on another server**: the app talks only to this server. Its
  stream is relayed, or, where the app follows redirects on a stream
  request, redirected to the source server's grant
  ([federation.md](federation.md#playback)). Each app's behavior is
  recorded in [Apps tested](#apps-tested).
- Automatic quality ([playback.md](playback.md)) isn't offered: Jellyfin's
  apps choose their own bitrate, and the server converts to what they ask.
  For that choice, `/System/Endpoint` reports `IsInNetwork` for the current
  request using [Automatic's home network](playback.md#automatic).
  Independently, `IsLocal` says whether the [client address](remote.md#named-proxies)
  matches the IP address the connection arrived at, treating IPv4-mapped
  addresses as IPv4. A missing address gives false. A different device on
  the home network gets `IsLocal: false` and `IsInNetwork: true`.
  Neither flag grants access.
- **Copies of several parts** (a movie on `cd1` and `cd2`) are one media
  source of the whole runtime, never `SupportsDirectPlay` or
  `SupportsDirectStream`: `PlaybackInfo` gives a `TranscodingUrl` to the
  stream that joins the parts ([playback.md](playback.md#streams)),
  copying what the app plays, and `/Videos/{id}/stream` answers `404` for
  them, starting nothing: the device's session playing goes on. Positions are in the whole movie, so the resume point is shared
  with the web client. Jellyfin itself makes each part an item of its own
  (`PartCount`, `/Videos/{id}/AdditionalParts`), which jellyfin-web queues
  one after the other with progress per part; this server gives no
  `PartCount`, so every app plays one item and one timeline. An app that
  sends no profile, taken to play files as they are, can't play one yet.


### Downloads

Decided by the owner (#567).

- **An app's device is one of the account's devices.** The device a
  Jellyfin-compatible app signs in from (its `DeviceId` and `Device`
  from the `Authorization` header) is recorded among the account's
  devices, named for the app and the device ("Infuse · Apple TV"), when
  it's first seen and at most hourly after. One that made
  way for another is recorded again as the app signs in again or its
  socket connects; one removed, only as the app signs in again. It is
  marked as an app's:
  it never checks in, collects a Bosh device download or is sent one, and
  isn't pushed to. Its id is the app's `DeviceId` hashed with the
  account, so two accounts' apps never share one. A `DeviceId` is
  compared exactly, as Jellyfin does: two that differ only in case are
  two devices, listed, named, removed and signed in apart. Case is
  ignored only by `/Sessions`' `DeviceId`, as Jellyfin's is, and in
  telling a cast receiver from the app whose token it was given. The one an app
  signed in with is its device until it signs in again, whatever its
  later requests' headers say.
- **A download is allowed** for a profile whose "download to this
  device" is on any device, or on chosen ones that include the app's
  device; else `/Items/{id}/Download` answers 404 and `CanDownload` is
  false. Off, or with downloads off for the whole account, a profile gets
  no copies of any kind
  ([accounts.md](accounts.md#limits)).
- **It is forgotten** as other devices are: unseen for a year, or removed
  by a profile that may manage everyone's downloads, which takes it out of every
  profile's chosen list and signs the app out there, as ending it in
  Apps and devices does: every Jellyfin sign-in of the account from that
  `DeviceId` ends, its sessions and socket closed (decided in #568). The
  `DeviceId` is kept with the device for that alone. Managers rename it
  like any other. An account
  holds at most as many apps' devices as it does devices that keep
  downloads; past that, the longest unseen not renamed and not connected
  makes way (an app
  reinstalled, or jellyfin-web in a cleared browser, is a new device
  each time), and with every one renamed or connected a new one isn't recorded, so
  downloads there go only to profiles allowed any device. It's tried again
  an hour later, or as the app signs in again or connects. A browser never
  takes an app's device over or checks in as it.

#### Smaller copies in Moonfin

Moonfin 3.2.0 requests a conversion on `GET /Videos/{id}/stream` with
`Static=false` and encoding parameters. A direct stream without those
settings, Home previews with numeric session IDs and no container,
and the HLS routes still play as usual. The conversion uses
the [download queue](playback.md#converted-downloads) and starts no play.
Optional Moonfin activity reports for the download, including a late
stop, don't move the viewer's place.

- The token must still work. Require its exact `DeviceId`, a
  `PlaySessionId` UUID and the `MediaSourceId` for this sign-in and
  version. A source alone doesn't authorize a conversion. Reusing a
  live ID on the same sign-in and device fails. Another sign-in can
  use the same ID independently. A retry starts from byte zero.
- Require current access to the title and library, downloads on that
  app's device and permission to convert. An explicit list of just
  Jellyfin apps suffices (decision 389 in #492). Check again while
  streaming and on each [progress poll](#moonbase-similar-titles-and-download-progress),
  even when sharing a conversion or reusing a finished file. Losing
  access or replacing the credential ends that request.
- Request MP4, a video codec list including H.264 and AAC audio with
  two channels. Bosh encodes 8-bit SDR H.264 even when HEVC or AV1
  comes first. The H.264 limits must allow that output and High
  profile. Check a supplied level against the encoded file. Select
  the absolute audio stream index or use the usual track for this
  profile. Silent video needs no audio index. No burned subtitles.
- `maxWidth` is an even ceiling from 2 to 1920 pixels. Video and
  audio bitrates are targets in bits per second, in whole kbit/s
  from 300 to 8000 and 64 to 192 respectively. The four
  [released presets](../docs/moonbase.md#similar-titles-and-download-progress-on-bosh)
  fit. Unsupported settings, HEAD and ranges fail without serving
  the original. Moonfin Web omits the device and play session IDs
  for a smaller copy. Use Original there.
- The response is a fragmented MP4 without a promised length.
  A wait of ten minutes without the next bytes, an attempt change
  after delivery starts or a failure breaks the response. The wait
  counts time in the queue. Bytes come about 12 s of the video at a
  time, minutes apart on a slow server. Closing the response releases
  only this reader. A matching reader can keep going.

### Trickplay

Seek previews, as Jellyfin 10.9 and later give them, for Swiftfin, Infuse,
jellyfin-web and Jellyfin Media Player
([scanning.md](scanning.md#seek-previews)). Jellyfin makes a set for each
width in its settings; this server makes one, 320 pixels wide, and
apps choose from the widths an item lists, so one is enough.

- **On items**: `Trickplay` is filled in when `Fields` asks for it, and
  on a single item (`/Items/{id}`, `/Users/{userId}/Items/{id}`), which
  gives every field. It's an object keyed by media source id (the
  `MediaSources[].Id` of the same sign-in), then by width as a string.
  Web reads the item before `PlaybackInfo` and keeps it across retries.
  For the current SyncPlay item, also list each copy's previews for
  three loads, counting the active stream if there is one. This covers
  Web's two retries, first without copying video and then without
  copying audio. A new item request refreshes the list. An app that
  changes streams more often without rereading the item can lose its
  seek previews until it reads the item again.

  ```json
  "Trickplay": {
    "6f0c…": {
      "320": { "Width": 320, "Height": 134, "TileWidth": 10, "TileHeight": 10,
               "ThumbnailCount": 720, "Interval": 10000, "Bandwidth": 3800 }
    }
  }
  ```

  `Width` and `Height` are one thumbnail's pixels, `TileWidth` and
  `TileHeight` the columns and rows of a sheet, `Interval` the
  milliseconds between thumbnails, and `Bandwidth` the bits a second the
  sheets take over the time they cover (a 475 KB sheet over 1,000 seconds
  is 3,800). Jellyfin works it out from the largest sheet; this server
  keeps only the set's bytes, so it's the whole set's over its time.
  `ThumbnailCount` and the playlist below count only thumbnails there are
  sheets for: fewer than the file's length needs when it couldn't be read
  to its end ([scanning.md](scanning.md#seek-previews)).
  A media source whose previews aren't made is left out, and an item
  with none made has no `Trickplay` (not an empty object), which apps
  take as nothing to show.
- **`GET /Videos/{itemId}/Trickplay/{width}/tiles.m3u8`**, with
  `mediaSourceId` (else the item's first), answers Jellyfin's image
  playlist, `application/x-mpegURL`: `#EXTM3U`,
  `#EXT-X-TARGETDURATION:` the number of sheets (Jellyfin's own quirk,
  kept), `#EXT-X-VERSION:7`, `#EXT-X-MEDIA-SEQUENCE:1`,
  `#EXT-X-PLAYLIST-TYPE:VOD`, `#EXT-X-IMAGES-ONLY`; then for each sheet
  `#EXTINF:` the seconds it covers (`Interval` ÷ 1,000 × `TileWidth` ×
  `TileHeight`, the last sheet only its own thumbnails'),
  `#EXT-X-TILES:RESOLUTION={Width}x{Height},LAYOUT={TileWidth}x{TileHeight},DURATION={Interval ÷ 1,000}`
  (`RESOLUTION=320x134,LAYOUT=10x10,DURATION=10` in the example)
  and its address, relative, as
  `{n}.jpg?MediaSourceId={id}&ApiKey={token}`; then `#EXT-X-ENDLIST`.
  Jellyfin puts the caller's token there; this server does too, so a
  player that loads the playlist's images without headers is let in, and
  answers `404` for a width it doesn't make.
- **`GET /Videos/{itemId}/Trickplay/{width}/{index}.jpg`**, with
  `mediaSourceId`, answers sheet `index` (`image/jpeg`). The player can
  cache it privately and revalidate it with `If-None-Match`. The sheet's
  tag changes when the set is made again. It takes the
  token as a header or `ApiKey` and `api_key`, as every route here does.
- **A copy of several parts** has no `Trickplay` yet: its timeline is the
  parts' joined, and joining their sets isn't built, as the web player's
  previews aren't for it either.
- **What the apps are believed to ask for**, from their code and notes,
  until CLI-16 ([hand-checks.md](hand-checks.md#clients)) checks it on
  devices: Swiftfin reads `Trickplay` by the playing source's id, takes
  the smallest width listed, and fetches sheets by index, never the
  playlist; it ignores `ThumbnailCount`. Infuse (from 8.5.11) shows
  server-made previews from Jellyfin when an item has them; which of the
  two routes it uses isn't known. jellyfin-web and Jellyfin Media Player
  fetch sheets by index. The shape above is Jellyfin's own
  (`TrickplayController`, `TrickplayManager.GetHlsPlaylist`,
  `TrickplayInfoDto`); the tile addresses carry `ApiKey`, as Jellyfin
  10.11 writes them, and `api_key` is taken too.

## Live TV

Jellyfin's Live TV API, over the server's one Live TV area
([live.md](live.md)):

| Jellyfin | The server |
|---|---|
| `GET /LiveTv/Info`, `/LiveTv/GuideInfo` | Live TV on or off for the profile, the guide's days |
| `GET /LiveTv/Channels`, `/LiveTv/Channels/{id}` | Channels the profile may see (its groups, not hidden), with number, logo, favorite, now and next |
| `GET|POST /LiveTv/Programs`, `/LiveTv/Programs/Recommended`, `/LiveTv/Programs/{id}` | The guide, by channels and time; programs matched to works carry the work's artwork and say if the profile has seen it |
| `PlaybackInfo` on a channel, `POST /LiveStreams/Open`, `/LiveStreams/Close` | Tuning ([live.md](live.md#tuning)): a media source with `IsInfiniteStream` and `RequiresOpening`; opening it tunes or joins a tuner, closing it leaves |
| `GET /LiveTv/Recordings`, `/LiveTv/Recordings/{id}`, `DELETE` | Recordings: copies with `origin: recorded`, which are also in their show or movie library |
| `GET|POST /LiveTv/Timers`, `/LiveTv/Timers/{id}`, `DELETE`, `/LiveTv/Timers/Defaults` | Single recordings |
| `GET|POST /LiveTv/SeriesTimers`, `/LiveTv/SeriesTimers/{id}`, `DELETE` | Recording rules, with padding, new episodes only, how many to keep, and priority where the app sends it |

- **Zapping**: a device holds one tuner. Tuning another channel from the
  same `DeviceId` leaves the last, so channel changes don't hold two
  connections.
- **The pause buffer** is offered as the live HLS playlist's window, so
  apps that let people pause and rewind live TV can, within it.
- **No connection free**: `PlaybackInfo` and `/LiveStreams/Open` answer with
  Jellyfin's playback error, and the socket sends a `DisplayMessage` saying
  every connection is in use. Taking over a connection isn't offered here
  (Jellyfin's API has no way to ask); people take over from the web client.
- **Taken over or taken back**: the device's socket gets `Playstate`
  `Stop`, then a `DisplayMessage` with the server's words, which name
  others only as [live.md](live.md#taking-over-among-local-viewers) allows.
  Endings the server falls behind on aren't lost: every play whose
  session no longer plays is then told why, where tuning still
  remembers (ten minutes).
- Channel groups have no place in Jellyfin's Live TV; they still limit what
  each profile sees, channels come in the group order
  ([live.md](live.md#group-order)), and favorites carry over.
- **A large lineup** ([live.md](live.md#a-large-lineup)) stays usable in
  Jellyfin's apps. Many of them load the whole channel list into their
  guide, and none of them has groups to choose from. So:
  - `/LiveTv/Channels` lists only the channels shown to the profile. A
    large provider's groups that weren't chosen are hidden, and never
    sent.
  - It honors `StartIndex`, `Limit` and `TotalRecordCount`, and pages at
    most 500 at a time. `Limit=0` gives none and the total, as it does for
    `/LiveTv/Programs`, `/LiveTv/Programs/Recommended` and finished
    recordings. As in Jellyfin, a recommended list of what's on now
    (`IsAiring=true`) takes it as none said, so gives its usual 20. It also
    honors `IsFavorite`, and
    `EnableFavoriteSorting` (favorites first).
  - `IsSports`, `IsNews`, `IsKids` and `IsMovie` are read from the
    channel's group: its kind from the provider's name ("UK| Sport" is
    sport), else the guide's categories. So an app's Sports or News view
    is a short list.
  - Channel names are cleaned of their providers' region prefixes
    ([live.md](live.md#channels-and-feeds)); a twin, another channel's
    name from another region, has its region after it: "BBC 1 HD (UK)".
  - **Channels in Jellyfin apps** (Settings → Live TV) is per server:
    every channel the profile may watch, or only its Favorites and pinned
    groups. It starts on every channel. When a profile may watch more than
    1,000, the setting says so and suggests the second.
  - `/LiveTv/Programs` is asked for by channel ids and a time window, as
    the apps already do. It answers for at most 500 channels at a time.
- Recording conflicts are worked out by the server; `Timers` show a
  recording that will be missed with its status.

Built so far, in `crates/jellyfin/src/live_tv.rs`, over `live`'s app
queries (`crates/live/src/apps.rs`):

- Everything in the table. Recordings and timers are in
  `crates/jellyfin/src/recordings.rs` ([below](#recordings-and-timers-as-built)).
- Live TV is a `livetv` view, and the user's `EnableLiveTvAccess`, where
  the profile may watch Live TV (its limits) and is listed a channel
  (Channels in Jellyfin apps, below): an app isn't shown access with no
  view. Where it
  can't, the view, the channels and the guide are empty, and a channel by
  id is not found. Channels and programs open as items (`/Items/{id}`),
  and are found by `/Items?Ids=` (with `IncludeItemTypes` `TvChannel` or
  `Program`, or none), as `/LiveTv/Channels` and `/LiveTv/Programs` give
  them, under the same access and groups: Swiftfin plays a program by
  finding its channel so. A channel opened as an item has its media
  source (as `PlaybackInfo` gives it before it's opened, with
  `Fields=MediaSources` by `Ids` too), which Swiftfin plays it from.
- A channel's logo is its `Primary` picture, loaded without a token as
  apps load pictures. Its tag is keyed from the logo's address, never
  the address itself. A logo that isn't there, or isn't a picture, isn't
  asked of the provider again for an hour; one whose server was busy or
  slow or unreachable (no answer in time, no connection, `408`, `429`,
  any `5xx` but `501` and `505`), for a minute. A new address, or a refresh of the provider's lineup, asks
  again. Whether an id is a channel, asked of every film's picture
  and play, is answered from the channels shown, held in memory and read
  again after each rebuild of the channels, or a minute.
- A channel's kinds come from its group's name alone, every kind it
  names ("Kids Movies" is listed for `IsKids` and `IsMovie`); the guide's
  categories decide only a program's (`IsMovie`, `IsSports` and the rest
  on `/LiveTv/Programs`). A program matched to a work
  ([live.md](live.md#as-built-recordings)) carries the work's picture as
  its `Primary` (its id opens the work's pictures, as a work's does) and
  the profile's watch state of it, where the profile sees the work.
- Without `ChannelIds`, the guide and `Recommended` read the first 500
  channels the profile is listed, favorites first. A guide asked for by
  start with no near end (Swiftfin's Programs tab sends no window) is
  read for the next 6 hours first, then 2 days, then all, stopping at
  the first that fills the page. A program's id is
  keyed from its channel and start, and remembered while the server runs
  (the most recent 131,072 listed).
- Playing: `PlaybackInfo` with `AutoOpenLiveStream` (as Swiftfin and
  Jellyfin Web ask) tunes at once; otherwise the source says
  `RequiresOpening` with its `OpenToken`, and `/LiveStreams/Open` tunes.
  The `LiveStreamId` (also the `PlaySessionId`) is 128 random bits, the
  server's; a `PlaySessionId` the app named is kept for its reports, and
  opens no stream.
  A device that plays the channel's codecs in MPEG-TS gets the raw stream
  as a direct stream (`/Videos/{id}/stream.ts?LiveStreamId=`); others get
  the transcoder's HLS as a `TranscodingUrl`. A stream request with the
  `LiveStreamId` needs no token, as Swiftfin's player sends none. Each
  request for the stream reads it apart, as tuning's do
  ([live.md](live.md#as-built-tuning)): LG's app opens it twice as it
  starts and keeps either, and the one kept holds the channel.
- Reports keep the session alive and say if it's paused. `Stopped` and
  `/LiveStreams/Close` leave it, and the connection goes at once. Live
  streams are held in memory, 1,024 at most: past that, the oldest whose
  session has ended goes, else the oldest, whose session is left and
  whose app is told why. What
  an app is told when its channel ends is in the language its
  `Accept-Language` asked for when it opened, else the server's. A
  report on a channel the profile may no longer see ends it. Starting a
  film on the device ends its channel, and tuning a channel ends its
  film.
- **Channels in Jellyfin apps** is `live_settings.jellyfin_channels`
  (`all` or `favorites_and_pins`) in Settings → Live TV's API. A profile
  with no pinned groups gets its start-here groups instead. One with
  neither, and no favorites, has no Live TV in the apps (no view,
  `/LiveTv/Info` off, and `EnableLiveTvAccess` and
  `EnableLiveTvManagement` false) until it stars a channel or pins a group in the web
  client: Jellyfin's apps can't star a channel here. Settings → Live TV
  sets it.

### Recordings and timers, as built

Over the server's recordings (`live::recordings`, [live.md](live.md#as-built-recordings)),
with the same rules: a member sees and changes only its own profile's,
an administrator everyone's.

- **Who records.** An administrator, or a profile whose limits let it
  watch Live TV and record (`live_tv.record`). Only they get
  `EnableLiveTvManagement: true` in the user's policy, which is what makes
  apps show record buttons. `/LiveTv/Info` has no field for recording, so
  it says only whether the profile has Live TV. A profile that doesn't
  record reads empty lists (timers, series timers, recordings), its
  programs carry no timers, and every change answers `403`. It gets
  `403` for timer defaults and `404` for a timer or series timer by id.
- **Timers** are recordings on the schedule; a timer's id is its
  recording's, which stays the same when a conflict moves it to another
  airing. `/LiveTv/Timers` lists what's scheduled and what records now,
  15 days ahead, by start (at most 5,000, well past the 500 the server's
  own schedule answers), filtered by `ChannelId`, `SeriesTimerId`,
  `IsActive` (recording now) and `IsScheduled` (still to record, conflicts
  too); a channel's or a series timer's are read on their own, so the
  most counts only theirs. `/LiveTv/Timers/{id}` answers whatever its recording became,
  so an app sees a timer moved, canceled or missed. For a caller who
  can record, a missing single timer or one outside the caller's schedule
  returns `200` with JSON `null`. A missing series timer and changes to a
  missing timer of either kind return `404`.
- **Status** is the recording's state: `New` (scheduled), `ConflictedOk`
  (moved to another airing by a conflict, still recording),
  `ConflictedNotOk` (in conflict, won't record), `InProgress`, `Completed`,
  `Cancelled`, and `Error` (missed or failed). Programs carry the same
  `Status`, with `TimerId` and, for a series', `SeriesTimerId` (also on
  a series' programs not yet scheduled, matched as the schedule matches
  them: by the guide's series id where both have one, else by title
  (the same but for case); a
  new-episodes-only rule marks only new ones). A program's picture is its
  matched work's; a recording's match stays with its program's id while
  the guide has the same program at that airing, though the guide's own
  matching found none.
- **Making one.** `POST /LiveTv/Timers` makes a one-program rule from the
  program's `ProgramId` (as listed; else `ChannelId` and `StartDate`),
  and `POST /LiveTv/SeriesTimers` a series rule, or a new-episodes-only
  one with `RecordNewOnly`, on the program's channel only when
  `RecordAnyChannel` is false. A series timer on a movie records the
  movie once, so it's a timer. Jellyfin's apps can't choose a library: a
  rule records into the first movies library the profile sees for a
  movie, the first shows library for the rest, and without one the app is
  told so (`400`). A series the profile records already (a rule of the
  same kind for the same series, by the guide's series id where both
  have one, else by title, on its channel or any) is
  left as it is, whether that rule schedules this airing or not; so is a
  program a one-program or movie rule made from the same airing still
  records, while one whose recording was taken off is replaced (removed
  and made again in one write, so a new rule that's refused leaves the
  old one), so the program records again, and a one-program rule that has
  nothing else left to record (it recorded the program) takes up this
  airing, a repeat, with the timer's settings
  ([live.md](live.md#as-built-recordings)). Two taps at once
  make one: the database keeps a profile's rules one a program or series
  ([live.md](live.md#as-built-recordings)), and the second tap, finding
  the first's rule, is answered as done.
- **Fields.** `PrePaddingSeconds` and `PostPaddingSeconds` are the rule's
  padding (taken within 0 to 3 hours); `Priority` is the rule's, as a
  number from −2 (lowest) to 2 (highest), 0 normal; `KeepUntil:
  UntilWatched` keeps each until watched, else `KeepUpTo` keeps the latest
  *n* (0 for all). `RecordAnyTime`, `SkipEpisodesInLibrary`, every day and
  `Daily` are always so.
- **Defaults.** With no airing, even without a tuner, `GET
  /LiveTv/Timers/Defaults` returns Jellyfin's starting settings for a
  series. `RecordNewOnly` is true and `RecordAnyChannel` is false. The
  channel id is all zeros, both dates are the start of year 1 in UTC
  and there is no program id or name. An empty `ProgramId` counts as
  absent. With a visible program (or its channel and start), the reply
  includes the airing and keeps Bosh's defaults of every episode on any
  channel. Both forms have no padding, normal priority and keep recordings
  until deleted. Without a channel and start to fall back on, an unknown
  program returns `404` and a malformed or all-zero id returns `400`.
  Creating a timer still needs an airing the profile can record.
- **Changing one.** `POST /LiveTv/Timers/{id}` changes a one-program
  timer's padding, priority and keeping. A series' episode has its series
  timer's, and one whose rule is gone has ended: sent back unchanged
  either is taken, changed it's refused (`400`, saying which).
  `POST /LiveTv/SeriesTimers/{id}` changes padding, priority, keeping and
  `RecordAnyChannel`; whether it records only new episodes stays as made
  (`400`), as the server's rules have no way to change it.
- **Canceling.** `DELETE /LiveTv/Timers/{id}` takes its recording off the
  schedule, or stops it if it records now (what it wrote goes, unlike
  Jellyfin, which keeps the part recorded), and a one-program or movie
  rule goes with it; a series' episode isn't recorded again. One that has just ended
  stays whole, with its rule. `DELETE
  /LiveTv/SeriesTimers/{id}` removes the rule and what it scheduled. What
  either recorded stays.
- **Recordings.** A finished recording is a copy of its work, so
  `/LiveTv/Recordings` lists the works, each once, the latest first, as
  the same items the libraries list: they open, play and resume through
  the items' routes. Filtered by `ChannelId`, `SeriesTimerId`, `IsMovie`
  and `IsSeries` (a movie is recorded into a movies library, the rest
  into shows, so the library says which), and `IsKids`, `IsNews` and
  `IsSports` by the guide's categories, which each recording keeps from
  its program. With
  `IsInProgress` (or `Status=InProgress`), those recording now, as their
  programs. A first page lists them all, to count them; the token's next
  pages page what it listed, building only their own items, for a
  minute, or until a recording the token sees is recorded or deleted (a
  member's own profile's; an administrator's, anyone's), until anyone
  records or deletes one of the works it could list (which changes the
  libraries that hold it), a rule is removed, what its profile may see of
  the libraries changes, or sign-ins may have ended (a profile deleted
  takes its recordings with it); and a page whose works aren't all there
  (the catalog merged one) is listed again.
  `/LiveTv/Recordings/{id}` takes a work's id (or a recording's).
  `Folders`, `Series` and `Groups` are empty: recordings sit in their
  libraries.
- **Deleting.** `DELETE /LiveTv/Recordings/{id}` and `DELETE /Items/{id}`
  delete the caller's own profile's finished recordings of that work (an
  administrator may delete anyone's by the recording's id): their copies
  and files go, and their rules don't record them again. Those items
  carry `CanDelete`; `DELETE /Items/{id}` deletes nothing else
  (`403`).
- **Programs of a series timer**: `/LiveTv/Programs?SeriesTimerId=` lists
  what it will record, paged. A series timer shows its next recording's
  program, else the airing it was made from, the same in the list as
  opened, however much is scheduled.
- **The guide's marks** are the caller's own: an administrator's guide
  shows its own profile's timers, not everyone's, as everyone's would
  mark nearly every program.

## Watch state

Apps share [the catalog’s watch history](catalog.md#peoples-data) with the web client.

- Reports (`/Sessions/Playing`, `/Progress`, `/Stopped`, `/Ping`) keep the
  place and the watched state, and show as sessions in the web client.
  `POST /Sessions/Playing/Ping` requires a nonblank `playSessionId` in the
  query. A missing or blank ID returns 400, even with an ID in the body.
  A ping keeps the named play alive at its last position and pause state.
  An unknown ID or one from another sign-in returns the same 204 and changes
  nothing. The server ignores the body.
  As in the web client, starting alone adds no play. Bosh keeps a
  position from 60 seconds inclusive and counts a viewing once at
  90% or the [credits marker](playback.md#progress-and-markers), whichever comes first. Jellyfin
  12.4 counts at start and can resume a ten-minute movie from
  30 seconds through 9 minutes inclusive. Bosh keeps the same rules
  across clients ([decision 345](https://github.com/sibartlett/bosh/issues/492#issuecomment-8114858811)).
  A report whose session has ended still counts with its play, so the title is
  watched once for it. One of a play the server doesn't know (it has started
  again since) marks a title watched in the last 6 hours no second time, nor
  do two that come at once; at the end again, the place that app went back to
  since goes, unless another was kept meanwhile. One that names no play is of
  the title's latest, but once that counted over 6 hours ago, a place before
  its end begins another viewing: the app plays a copy it keeps.
- `POST /UserPlayedItems/{id}` marks the item played and clears its
  position. With `datePlayed` it sets that date and adds a play, even
  on a retry. Without a date it keeps the last play date or uses now.
  Either way it sets the count to at least one. `DELETE` clears the
  played flag, date, count and position, even on a partly watched item.
  A show or season mark covers episodes here, including specials.
  Unplaying also resets visible missing episodes. A double episode's file counts as one item.
  Neither operation changes fields imported on the folder itself.
  Direct episode reads agree with the lists immediately, even when
  Jellyfin 12.4 still returns the previous state until restart.
- `POST /UserItems/{id}/UserData` changes just the non-null fields
  supplied, in one write. `Played`, `PlayCount`, `LastPlayedDate` and
  `PlaybackPositionTicks` are independent. A title can be played and
  have a position. No playback thresholds apply. A show or season write
  leaves its episodes alone and its played flag still reads by episode
  counts. `GET` reads the same data an item carries.
- In `UserData`, send `Played`, `IsFavorite` and `Likes` as JSON booleans.
  `LastPlayedDate` takes an ISO date such as `2024-05-06` or a timestamp
  such as `2024-05-06T12:34:56.1234567Z` (UTC unless an offset is given).
  Only the `datePlayed` query also accepts compact UTC `yyyyMMddHHmmss`.
  Dates and positions keep 100 ns ticks, including dates before 1970.
  Zero and negative counts and positions are accepted. A binding error
  gets a JSON 400 naming `$` and `userDataDto`. An array or object in
  `Key` or `ItemId` gets `$.Key` or `$.ItemId` in place of `$`. If a field
  occurs twice, both values must bind. A final null leaves the stored
  value alone. An out-of-range rating
  gets a plain text 400. Neither changes any field. The same rules apply
  on `/Users/{user}/Items/{id}/UserData`.
- `IsFavorite` and `/UserFavoriteItems/{id}` change My List for titles
  it holds. Other favorites, including episodes, stay on the item.
  `Likes` and `/UserItems/{id}/Rating?likes=` set 10 for a like, 1 for
  a dislike. `Rating` (0 to 10) takes precedence, with 6.5 and up a
  like. Deleting a rating clears it.
- These four routes accept `userId` in the query or the older
  `/Users/{userId}/…` path. An absent or zero id means the signed-in
  profile. Only an administrator may name another profile (otherwise
  403). An unknown profile or an item outside the target profile's
  libraries or limits gets 404. This also applies to existing app tokens.

## Sessions and remote control

- **`/socket`** (`?ApiKey=` or `api_key=`, or the token in the
  `Authorization` header) keeps an app told of changes to the libraries
  its profile may see (`LibraryChanged`: the movies, shows, seasons and
  episodes there it sees that changed since it was last told of the
  library, or since it connected, at most 500, those that first had a copy
  there since then as `ItemsAdded` (a show or a season: the first episode
  there the profile sees) and the library as `FoldersAddedTo`, the rest as
  `ItemsUpdated`, both told apart by the catalog's change number rather than the clock
  ([catalog.md](catalog.md#changes)), so a scan written after the app was
  last told adds what it found, whenever it began; the library itself
  updated when none did, or when something left it, a title there its
  profile may not see changed (one an edited rating or label has just
  hidden, say, which is never named) or a collection of it changed,
  wherever it was changed (a Jellyfin app, the web client, a tool), though
  not when it only moved among Home's or the library's rows; what left the
  library isn't kept, so `ItemsRemoved` stays empty; a scan's end tells of the
  library scanned and, when it may have changed titles, of the others that
  hold some of the same), its
  profile's watch state (`UserDataChanged`), commands for it (`Playstate`,
  `GeneralCommand` with `DisplayMessage` among them, `Play`), and, when it
  asks with `SessionsStart` (`"due,period"`, a second to a minute), the
  sessions its profile sees (`Sessions`, when they changed).
- **Catching up.** When the event hub's forwarder falls more than 256
  changes behind, it asks each connected socket to check all its visible
  libraries once. A socket that falls behind does the same. It reports
  counted changes since it last told the app about each library. For watch
  state it sends one `UserDataChanged` with the latest state of up to 500
  changed works the profile can still see, excluding changes already
  reported (it remembers the last 1,024). If the opening counter couldn't
  be read, the socket counts from the earliest notification it receives.
  If it falls behind before receiving one, it reads up to 500 recent
  works on that profile, which can include marks made before it opened.
  If a read fails, the socket retries at a sign-in check after 30 seconds,
  then after 60, 120 and at most 240 seconds between attempts. It warns
  once per socket and stream until that stream recovers. Further changes join the
  pending read. A scan whose library list couldn't be read still prompts
  a refresh even if no count changed. The socket remembers up to 64 such
  libraries. If the list overflows or the socket falls behind again during
  that retry, it refreshes all visible libraries once. It checks the
  original token and current limits before reading changes and waits if
  it can't check them. Closing the socket discards pending work. On
  reconnect, apps need to read their libraries, collections and watch
  state again to see changes missed while disconnected.
- **Messages and sign-ins.** Messages are
  Jellyfin's: `MessageType`, a `MessageId` written as Jellyfin writes
  ids, and `Data`; sent as text, read as text or binary (Swiftfin sends
  binary). As Jellyfin does, the server says `ForceKeepAlive` (60) as it
  opens, answers every `KeepAlive` (Swiftfin drops a socket whose
  keep-alives go unanswered), says `ForceKeepAlive` again to a socket
  silent for 45 seconds and closes one silent for 60 (4408). It checks the
  token every 30 seconds, before each sessions update and at once
  when sign-ins may have ended (an
  app ended in Apps and devices, signed out everywhere, an account
  disabled or deleted, a password changed or set), without counting as
  using it, and closes (4401) when the sign-in ended, or when it couldn't
  be checked for 5 minutes, as the server's own sockets do; an app whose
  sign-in ended is no target from then on, as signing out in the app
  (`/Sessions/Logout`) takes it off the targets at once; a token whose
  account is disabled or holds for its password can still sign out,
  though it can do nothing else. An app that signs in again with its app
  password goes on with its sign-in by a new token: the old one's socket
  closes (4401), and the app is the same target again once it says what it
  can do and opens a socket with the new one, showing nothing playing until
  it reports. An app may send 5 messages a second (bursts of 20), and is closed (1008) past 100 refused. A socket
  the server closes waits for the app's close in answer, a second at
  most, as the server's own do ([api.md](api.md#remote-control)).
- **What an app can do** is what it last said in `/Sessions/Capabilities`
  (query, lists repeated or joined; Swiftfin) or
  `/Sessions/Capabilities/Full` (body; Moonfin): `SupportsMediaControl`,
  `SupportedCommands` and `PlayableMediaTypes`, kept for its sign-in as
  Jellyfin keeps them for its session, in memory and with the sign-in
  itself, so a restart, or an app forgotten from memory (past 4096, the
  longest unseen without a socket open), is a target again as its socket
  opens, before it says them again. A cast receiver says its own with the
  token its app gave it. Named as another app on another device than signed
  in, it's answered 204 and nothing it said is kept, so the app stays as it
  was, or, not heard from since a restart, is known by the name it signed
  in with. So is what plays in Activity for any app not heard from since.
  What a receiver plays isn't its app's either: its reports keep its place
  and show it in Activity, but the app is listed playing nothing, as a
  pause or a seek sent to it would reach the phone; what the app played
  itself is over once its receiver starts something, as one thing plays at
  a time for a sign-in.
- **The web client controls Jellyfin apps**: an app that said
  `SupportsMediaControl`, while its socket is open, is a target
  ([api.md](api.md#remote-control)) of kind `jellyfin_app`, a player of
  its sign-in's account and profile, named for its device (the name the
  person gave it, [playback.md](playback.md#an-accounts-devices), else as
  the app names it), with its app's name and version, under an id made from its sign-in (the same each time
  it connects, and the `SessionInfo.Id` its sign-in answered). With
  several sockets open, commands go to the newest; one closing leaves the
  others. Its state is its reports' (`/Sessions/Playing`, `/Progress`,
  `/Stopped`: the title, place, paused, volume, tracks; the tracks to
  choose from are its copy's). Reports carry no order of their own, but
  most name their play (`PlaySessionId`), which the server gave out in
  order: a report, a start too, of a play older than the latest one
  started came late, and changes nothing. One naming no play known is
  judged: progress for a title it moved on from by starting another, or
  from before where it stopped a title, changes nothing, nor does a stop
  for a title other than the one playing. It takes `pause`, `resume`,
  `seek`, `next`, `previous` and `stop` (`Playstate`); `play` where it
  plays `Video` (`Play`, from the place asked or its profile's resume
  point, with the copy and tracks chosen; a title its profile may not see
  isn't sent); `tracks` where it lists `SetAudioStreamIndex` or
  `SetSubtitleStreamIndex`, and `volume` where it lists `SetVolume`
  (`GeneralCommand`, its arguments as text). A command needing what it
  didn't list (subtitles without `SetSubtitleStreamIndex`, muting without
  `Mute` and `Unmute`) is refused as unsupported, never sent to be
  ignored; a command that changes nothing (`tracks` or `volume` with
  neither field) too. Jellyfin's apps don't answer
  commands, so one is carried out once it's on its way; one an app is too
  far behind to take answers busy.
- **Jellyfin apps control other sessions** of the same account:
  `GET /Sessions` lists the targets the app's profile sees, as
  `SessionInfoDto` (the web client's players as `Bosh`, Jellyfin apps by
  their own name and device id, and the household's cast devices; a
  device the person named has that as its `DeviceName`, with
  `HasCustomDeviceName`); the
  app's own session is always listed, as Jellyfin lists it, though it be
  no target (no media control, or no socket open), and never as one its
  commands reach. A session's `SupportedCommands` are only those it
  takes: an app's, those it listed; a Google Cast device's, no muting.
  Only Jellyfin's values are used in its enumerations (Swiftfin refuses a
  list with one it doesn't know);
  `ControllableByUserId` keeps those its commands reach, and `DeviceId`
  those of a device. `POST /Sessions/{id}/Playing` (`PlayNow`,
  `PlayNext`, `PlayLast` and `PlayShuffle`: Queues, below), `/Playing/{command}` (all of `PlaystateCommand`:
  `PlayPause` by the state, `Rewind` and `FastForward` 10 seconds),
  `/Command` and `/Command/{command}` (`SetVolume`, `VolumeUp`,
  `VolumeDown`, `Mute`, `Unmute`, `ToggleMute`, `SetAudioStreamIndex`,
  `SetSubtitleStreamIndex`, `DisplayMessage`) and `/Message` send them
  commands, by the same rules as the server's own remote control
  ([api.md](api.md#remote-control)); answered `204`, `404` for a session
  that isn't there or isn't the account's, `403` for another profile's,
  `400` for what the session doesn't take. A message is shown only on a
  Jellyfin app that lists `DisplayMessage`; the server's own players and
  cast devices don't show messages. Sessions of other accounts are never
  listed or reachable.
- **Remote browsing.** `POST /Sessions/{id}/Viewing` requires a nonblank
  `itemId`, `itemName` and a Jellyfin item type name in `itemType`. Invalid
  input returns 400. As for messages, a missing target or one in another
  account returns 404 and another profile's target returns 403. Only a
  connected Jellyfin player that lists `DisplayContent` takes the command.
  Another kind of target or an app without that capability gets 400.
  Under [decision 348](https://github.com/sibartlett/bosh/issues/1099),
  the item must be visible to both sign-ins. Bosh looks it up as for
  `/Items/{id}` and checks that the remote and player still share the
  same account, profile and access. A missing or hidden item gets 404.
  A 204 means Bosh queued a `GeneralCommand` named `DisplayContent` on
  the selected player's newest socket, with the item's ID, name and type
  from Bosh. The player decides whether to open it. System commands and
  adding or removing users on a session still return 400.
- **Queues** ([playback.md](playback.md#the-queue)): on a session whose
  queue the server holds (the web client's players, casts); other
  `PlayCommand`s (`PlayInstantMix`) answer `400`:
  - `PlayNow` plays `ItemIds[StartIndex]` now, and with more than one id
    puts the ones after it at the front of Up next, in order, as Play next
    would (Jellyfin's apps send an album or a season this way). To a
    player playing nothing, they go in the queue its session picks up.
    Titles of the other kind among them (a track after a film) go in a
    queue of theirs, which the device's next track picks up.
  - What a command put in the queue is taken out again if the player
    refuses it or isn't there to be sent it; one that doesn't answer in
    time, or goes after it was sent it, may have played it, so what was
    put in stays.
  - `PlayNext` is Play next, and `PlayLast` is Add to queue, with every
    id in `ItemIds`, in order; a playlist or collection adds what the
    queue's rules say it adds (a show or season too, with Shows). To a
    player playing nothing, they make the queue its next session picks
    up.
  - At most 100 ids are read, as many as an add takes, and with
    `PlayNow` the one played besides; those past it are left out.
  - `PlayShuffle` is Play shuffled: the ids' titles (all of a show's or a
    season's aired episodes, a playlist's or collection's items), 100 at most
    and picked from them all, in a random order,
    the first playing now, replacing the queue. To a player playing
    nothing, the rest are the queue its next session picks up, or on a cast
    device the queue of the one it starts. They are a list's, not added by
    hand, so the next list played takes their place. Tracks to
    one that plays a film, or the other way round, start a new queue.
  - Each title is checked against the session's profile; one it can't
    see answers `404` and nothing is added. A full queue answers `400`,
    naming it; a track added to a queue of video, `400` too.
  - `GET /Sessions` reports the queue as `NowPlayingQueue`: what plays
    now, then Up next, then the source's next one, each as
    `{ "Id", "PlaylistItemId" }` (the work's id and the entry's id), and
    `PlayState.PlaylistItemId` as what plays now; `NowPlayingQueueFullItems`
    stays empty, as Jellyfin's apps that show a queue fetch the items
    themselves.
  - On a Jellyfin app's session, the command is sent to the app as
    Jellyfin's `Play` with that `PlayCommand` and the ids its profile
    sees: `PlayNow` always, the others where the app listed `PlayNext`
    (whether Moonfin and Swiftfin do is checked in phase 1c), else `400`;
    the app keeps its own queue, and its `NowPlayingQueue` is what it
    reports, shown read only. A title named twice is sent twice. A
    remote's Play from a playlist, collection or box set (`from`) sends
    the list's titles after the place played, as its source would follow
    it here: of the played title's kind, without extras or titles with no
    copy or not aired yet, 100 at most.
- **What Moonfin and Swiftfin do**: Moonfin can be controlled fully
  (play, pause, seek, next and previous, tracks, volume, messages) and
  controls other sessions from its remote and its "play on". Swiftfin can
  be controlled for video (play, pause, seek, next and previous, tracks;
  it ignores volume and messages, and so isn't offered them), and its
  administrators' session screen pauses, resumes, stops and sends
  messages.

### Saved group players

A Jellyfin remote, including Home Assistant, can select a [saved device
group](playback.md#saved-device-groups) as one Bosh player. It needs no
SyncPlay support. The players in the group still have to support
[synchronized playback](api.md#synchronized-sessions).

- `GET /Sessions` and the socket's `Sessions` feed include one player per
  saved group in the signed-in account, even while idle. Its `Id` and
  `DeviceId` stay the same across sign-ins, changes to the name or members
  and server restarts. Deleting the group removes that address, even when
  a session continues. No member names, addresses or tickets appear on
  the group. Another account sees no group, even in the same home.
  If saved groups can't be read, individual sessions stay listed. Both
  lists omit groups until their visibility can be checked again.
- The group offers video playback only while every saved member is
  reachable for synchronized playback. Casting permissions and pairing
  apply as in Bosh. An idle group that can't start stays listed without
  media control and drops out of `ControllableByUserId` results.
- `PlayNow` takes one video and an optional `StartPositionTicks`. The
  server checks the saved version, the whole selection and the profile's
  access before sending plans. A remote can't confirm a smaller selection,
  so an unavailable member prevents a start. A 204 means the coordinator
  accepted the request. If a player fails to load, leaves or misses the
  ten-second wait for readiness, the attempt ends for everyone. Each
  selected player must stay ready and confirm playback within ten seconds
  of the scheduled start. A failure, disconnect or stream replacement
  that loses readiness before all confirmations cancels the attempt.
  Buffering in a selected room, even during a corrective seek, puts
  everyone back into preparation. After a pause or a new preparation,
  all selected rooms must confirm the same new start. A player that
  joined later can catch up. After all confirmations the usual recovery
  rules apply.
- The group follows the running session started with that saved selection,
  including one started in Bosh. If several are running, the newest
  takes precedence. A one-time choice of the same devices stays separate.
  Only the starting profile with access to the current work gets
  the item, artwork, place, queue and controls. The account must still
  have access to each TV playing in the group, including a TV waiting
  for a new selection to start. A different home account can stop
  [that TV alone](casting.md#targets). The group reports the shared
  clock. Pause, resume, toggle, seek, rewind, fast-forward, next, previous
  and stop use that clock too. Previous returns to the start of the title.
- `PlayNext` and `PlayLast` add to the live shared queue under the same
  profile checks as in Bosh. If a handoff is waiting for the new players
  to start, the queue stays with the previous play. The server answers
  503 and the remote can retry after the handoff.
  No idle queue, shuffle, multi-item `PlayNow`,
  forced copy, volume or track choices are offered on the group. Each
  device keeps its own sound and subtitle settings.

## Discovery

Jellyfin's apps look for servers on the local network by UDP broadcast on
port 7359 ("who is JellyfinServer?"). The server answers with its address,
id and name:

- only to addresses on the local network (private, link-local,
  unique-local and loopback, as the server tells the home network);
- on by default, and the administrator can turn it off in Settings →
  Other apps, which lets the port go;
- at most a few answers a second, so it can't be used to flood: three at
  once and one a second to an address, ten at once and five a second to
  everyone.

As Jellyfin's server does: one IPv4 socket on every address (Jellyfin
has no IPv6 one, and its apps ask over IPv4), the words found anywhere in
a datagram, in any case, and the answer
`{"Address", "Id", "Name", "EndpointAddress": null}` in its names and
order. `Address` is the server's URL on the network the question came
from: its address on the way back to the app (or the one address it
listens on), with its HTTP port; never a loopback address to an app
elsewhere. `Id` is `/System/Info/Public`'s. A server listening on its own
computer alone answers apps there alone; one listening on an IPv6
address alone doesn't listen at all, nor does one on every IPv6 address
(`[::]`) whose socket takes IPv6 alone (`IPV6_V6ONLY`, read from it:
Windows' default, and Linux's with `net.ipv6.bindv6only=1`). A question
with no address to answer with spends its own address's allowance alone,
none of everyone's, and finding the way back to an app is limited of
itself (twenty at once, then ten a second). Another program on UDP 7359 (a
Jellyfin on the same computer) is said in the log and in Settings →
Other apps, and the server goes on without it, trying the port again
every minute. On Windows, an app that closed its socket before its
answer came makes the next read fail (`WSAECONNRESET`); that read is
passed over, which loses nothing, so the socket isn't changed
(`SIO_UDP_CONNRESET` would take `unsafe` for no more). The port is `discovery_port` in the config file, for tests:
apps look on 7359 alone.

## Collections, playlists and editing

As Pley does it:

- A successful rename and replacement returns the new name on the next
  item read and the saved order on the next read of the entries, without a scan.
  Playlists are their owner profile's alone. Making one public or shared
  answers `400`. Each occurrence of a title has its own `PlaylistItemId`.
  Moving or removing it affects just that entry, even when the same title
  appears twice. The next read shows the new order. Other profiles get
  `404` on reads and edits. Apps can't change a smart playlist's entries.
- Collections belong to a library. Only a manager can create one, add
  titles or remove them. A nonempty `parentId` must name a movie or show
  library the profile can see. An invalid parent gets `400` even with initial
  titles, and the read-only Box sets view gets `403`. Without a parent,
  Bosh uses the first title's library. If the app omits both `parentId`
  and `ids`, Bosh creates an empty collection only when the profile sees
  exactly one movie or show library. With none or several, it returns
  `400`. A blank parent or a list with no valid IDs can't trigger automatic
  selection. Every title added must belong to the chosen library. A manual
  collection keeps insertion order by default.
- Built: a **Collections** view (`CollectionFolder`, `CollectionType`
  `boxsets`) holding each collection the profile sees as a `BoxSet`, its
  built-in ones (Recently Added and the rest) apart, and a **Playlists**
  view (`ManualPlaylistsFolder`, `CollectionType` `playlists`) holding the
  profile's playlists as `Playlist`s, each view listed only where it has
  something. `/Items?ParentId=` a view, a box set or a playlist lists it
  (a box set in its order, a playlist's entries with their
  `PlaylistItemId`), as does `IncludeItemTypes=BoxSet` or `Playlist`
  alone. `IncludeItemTypes`, `ExcludeItemTypes` and `MediaTypes` narrow what
  a box set or a playlist lists. With `Recursive` too, item or media types
  asked for find the seasons and episodes here of the shows it holds, where
  each show stands, in the show's run's order, specials last: so
  jellyfin-web, which plays a box set by `Recursive` and `MediaTypes`, plays
  its shows' episodes. An episode it holds itself comes once, in its own
  place, and a show a playlist holds twice is opened once, where it's first.
  The [sorts and filters](#browsing) of a library apply to all of that, before
  it's paged and counted, as Jellyfin 12 sorts and filters what a folder
  holds: each of `SortBy`'s sorts in turn, what's alike in the list's own
  order, and with no `SortBy` (or `Default`) the list's own order alone; a
  search finds a season or an episode with no copy by its title as it does
  other titles, accents and word order aside, and its nearest come
  [before all of those](#browsing). A shuffle gives every entry a place, also two of one title.
  `/Playlists/{id}/Items` takes no types, sorts or filters, as in Jellyfin.
  A list of collections or playlists themselves is narrowed by `SearchTerm`,
  the `NameStartsWith` filters, `ImageTypes` and `ExcludeItemIds`; a filter
  only a title can meet (`IsFavorite`, `Genres`, `IsPlayed=true`, an age
  limit) finds none of them. With no `SortBy` (or `Default`) they come
  collections first, then box sets, then playlists, each by name. Sorted,
  the three are one list: by `SortName` or `DateCreated`, or shuffled; by
  another sort they're all alike, so by name; and a search puts the nearest
  first, then those as near by name. An episode whose file is gone keeps its place in
  a list, whatever `IsMissing=false` says. A box set's or playlist's `Primary` picture is the one the web
  client shows: its chosen poster, else the cover the server composes
  ([catalog.md](catalog.md#a-collections-cover)); an empty one has no
  `Primary` image tag, as on Jellyfin's own server, and the app draws its
  own placeholder. A collection that holds nothing for the profile (one
  made by `POST /Collections` with no works among them, until something is
  added) follows the web client's rule
  ([catalog.md](catalog.md#collections-and-playlists)): administrators see it, listed
  under `IncludeItemTypes=BoxSet`, in the Collections view and opened by
  its id; anyone else is shown none of these (`404` by its id), unless it
  holds a rule about the person looking. `POST /Collections?name&ids&parentId`, and `POST` and `DELETE
  /Collections/{id}/Items?ids`, answer as Jellyfin does (`{"Id"}`, then
  `204`); until tokens have scopes (phase 1c) they take an
  administrator's profile's token, and a collection made here is kept by
  that token, named as its app is
  ([catalog.md](catalog.md#collections-and-playlists)). `POST
  /Playlists` (query or `CreatePlaylistDto` body), `GET` and `POST
  /Playlists/{id}` (`PlaylistDto`, `UpdatePlaylistDto`), `GET`, `POST`
  (`ids`, `position`) and `DELETE` (`entryIds`) `/Playlists/{id}/Items`,
  `POST /Playlists/{id}/Items/{entry}/Move/{index}`, and
  `/Playlists/{id}/Users` (nobody else) are answered too. `Ids` in
  `UpdatePlaylistDto` replaces the entries the token sees, the new ones
  taking their places in order: entries hidden from it stay where they
  were among them. Its `Name` and `Ids` are saved together: a name that's
  refused changes neither.
- **Collection and playlist pictures without a token**: apps load
  pictures without one, and a work's id then opens its pictures
  ([Pictures](#pictures)), but a composed cover shows several works and
  must never show one the viewer can't see, so `/Items/{id}/Images/Primary`
  for a box set or a playlist answers:
  - **With a token**: the cover composed from the works that profile sees;
    when it sees none, the listing gave no tag and the picture answers
    `404`, as Jellyfin's does for an item without one.
  - **Without one, with a `tag`** that names a cover composed for this
    collection or playlist: that cover. A listing gives the tag
    (`ImageTags.Primary`) for the cover composed for that profile, which
    holds only works it sees, and the tag is opaque (keyed with `secret.key` over the
    collection's, box set's or playlist's id and the cover's key,
    [ops.md](ops.md#keys)), so it can't be worked out from posters one
    already has, nor replayed on another collection's id to show it a
    cover it never had. This is how an app's grid, listed with a token and loaded
    without one, shows each profile its own cover.
  - **Without either**: the chosen poster; else a cover composed only from
    works that every profile shown the collection sees (its works as
    [catalog.md](catalog.md#a-collections-cover) picks them, where they're
    among those); else no picture (`404`). An id opens pictures only once
    the server has given it out, and it's given out only in a listing to a
    token whose profile is shown the collection, so a profile that isn't
    (its library or every work in it hidden) takes nothing away from the
    cover. Who is shown it is worked out at each request, so limits
    changed since count at once. A playlist is its profile's alone, so its
    id is too, and its cover is composed from what that profile sees. A
    `404` says nothing of the works, nor that the collection is empty for
    anyone, only that no work in it is one all of those profiles see.
  - **A box set** answers the same way ([Box sets](#box-sets)), with TMDB's
    poster after the chosen one: chosen, else TMDB's, else a cover of
    films that every profile shown the box set sees, else none.
  - **Backdrops** (`/Items/{id}/Images/Backdrop`) of a collection or box
    set: a chosen backdrop, or a box set's TMDB backdrop (unless Automatic
    was chosen over it), is served with or without a token, as a chosen
    poster is. An automatic one, the first film's, is the first film that
    profile sees with a token, and without one the first film that every
    profile shown it sees (no `tag` path: an app that loads pictures
    without a token shows that one); else none (`404`). It never shows a film the
    viewer can't see.
  - Why not always the profile's cover, or always none: without a token
    the server doesn't know whose request it is, so a profile's cover
    could show a child's profile a work it can't see; and none at all
    would leave most apps, which load pictures without a token, with no
    covers. What every profile shown it sees is safe for anyone the
    server gave the id to. An app that still holds the id of a collection
    its profile is no longer shown can be answered with a cover of works
    that profile doesn't see.
    The first-work poster served without a token before took every work
    into account, which this closes.
- Not built yet: editing metadata and pictures. When it comes, they are
  edited only with a `manage` token, each edit saved as an `owner` value,
  so refreshes keep it ([catalog.md](catalog.md#metadata)). Fields the
  catalog doesn't keep answer `400`, naming them. Until then there's no
  route that edits a work's details.
- Titles are never deleted through this API.

### Moonbase ratings and collection order

These direct calls require the same live Jellyfin token and sync policy as
[Settings](#moonbase-settings). A different `userId` gives 404, even for an
administrator. Signing out keeps both preferences.

- `GET /Moonfin/UserRatings/Mine` returns `Items` for the signed-in profile's
  rated works in visible movie and show libraries. Each has `ItemId`, numeric
  `Rating` and Boolean `Likes` (6.5 or higher). It uses the [same scores and
  writes](#watch-state) as Jellyfin, including zero and fractions. Clearing a
  rating removes the entry. Moonfin sorts the IDs and applies library filters.
- `GET /Moonfin/Collections/{id}/Order` returns the profile's saved array of
  IDs in order, or `[]` without a preference. Only current visible members
  qualify, including episodes of member shows as in a recursive listing.
  A title that leaves the collection or becomes hidden disappears from the
  response. It can regain its place if it returns before the next save.
  Moonfin appends new members in release order.
- `POST` to the same path replaces the preference across devices. An empty
  array clears it. Both return 204. The server checks the session, limits
  and membership again after reading the body. Only the first 5,000 visible
  members and, for shows, the first 5,000 episodes in the recursive listing
  qualify. Neither method changes shared order, membership or edit rights.
- Missing or hidden collections, built-ins, provider box sets and playlists
  give 404. So does an ID outside the visible membership. Malformed JSON,
  a non-array, an invalid ID in the array or a duplicate gives 400. The body
  must be JSON (415) and stay within 256 KiB and 5,000 IDs (413). A failed
  save leaves the previous order intact.

## Box sets

TMDB's film series are box sets, not collections
([catalog.md](catalog.md#box-sets)), so they leave the Collections view
and have a view of their own, which Jellyfin apps reach as they reach any
collection view:

- **The view**: a `CollectionFolder` named "Box sets" (in the profile's
  language), `CollectionType` `boxsets`, listed after Collections and
  before Playlists, and only where it holds something for the profile.
  Its own id, fixed per server, keeps it apart from Collections.
- **Its items**: each box set the profile sees, as a `BoxSet` with its
  name (TMDB's, as given), summary, `Primary` picture (its cover as the
  web client shows it, [catalog.md](catalog.md#box-sets): its chosen
  poster, else its own from TMDB, else the cover composed from its films
  here; none, with no tag, when the profile sees none), `Backdrop` (the
  chosen one, else its own from TMDB, else its first film's here; none
  when chosen so) and `ChildCount`, sorted by name. A box set
  is listed here as in the web client's Box sets
  ([catalog.md](catalog.md#who-sees-a-box-set)): with two films the
  profile may see; a hidden one never. A hidden one's pictures load only
  with an administrator's token, never without one.
- **Inside one**: `/Items?ParentId={box set}` lists the films the profile
  may see, in release order, as `Movie`s. Films the server doesn't have
  aren't offered: Jellyfin has no item for a film that isn't there, and
  apps would offer to play it.
- **A film's box set**: a `Movie` the profile sees carries nothing new;
  Swiftfin and the web app find "more in this set" through
  `/Items/{id}/Similar`, which ranks the set's films first
  ([catalog.md](catalog.md#more-like-this)).
- **Read-only**: `POST /Collections/{id}/Items` and `DELETE` on a box
  set, and `POST /Collections` naming a box set's view as its
  `parentId`, answer `403`; a box set is changed only in the web client.
  `POST /Collections` without a parent still makes a collection in the
  Collections view.
- `IncludeItemTypes=BoxSet` alone lists both views' items: collections
  first, then box sets. The view a `BoxSet` is in is its `ParentId`.

## Activity monitors

Not built yet: it waits on tool tokens and the `activity` scope
([Signing in](#signing-in)). Until then a monitor's sign-in is an app's,
and `/Sessions` lists only its own account's sessions.

Tracearr and other monitors that speak Jellyfin's API connect with a token
made in the web client with `activity`: `GET /Sessions` lists everyone's
playback (who, device, title, place, paused, how it plays), and `/Users/Me`
says the token is an administrator, because monitors take only an
administrator's key. The token still can't change or administer anything.
Players' addresses aren't given out.

## Home Assistant

Home Assistant includes a Jellyfin integration. The [released client run](../docs/jellyfin-clients.md)
checks setup and playback with Moonfin Web.

- **What it gives**: a media player for each controllable session of the
  account (the web client's players, Jellyfin apps, casts and [saved groups](#saved-group-players)), with play,
  pause, seek, stop, volume and playing a chosen title, and its "Play
  next" and "Add to queue" (`PlayNext` and
  `PlayLast`; Queues, in [Sessions](#sessions-and-remote-control)); a sensor counting
  active sessions; and browsing the libraries in Home Assistant's media
  browser, to play titles on its other players (speakers, Cast devices).
- **Signing in**: its form asks for the server's address, a name and a
  password. The account's own password works for an account without
  two-step sign-in; otherwise, or by choice, an app password made for
  Home Assistant, which can be ended on its own.
- **Whose sessions**: those of the account it signed in as, as for any
  Jellyfin app ([Sessions](#sessions-and-remote-control)), so it should
  sign in as the household's account to see the household's TVs.
- **What it calls**: `/System/Info/Public`, `/Users/AuthenticateByName`,
  `/DisplayPreferences/usersettings` (whose `Id` it takes as the config
  entry's), `/Sessions` (polled), the session commands, `/Users/{id}/Items`
  for browsing, item images, and stream addresses for its media browser
  (`/Videos/{id}/stream?static=true` and `/Audio/{id}/universal`), which
  carry the token as `ApiKey`, since it hands them to other players. That
  token has a Jellyfin app's scopes, so a leaked address opens that
  profile's libraries and playback and nothing administrative, and ending
  the app's sign-in (or its app password) ends it.
- **What a session shows**: the title playing, its length, year and
  poster: the poster's tag in `ImageTags` and the backdrop's in
  `BackdropImageTags`, as an item's, so Home Assistant shows the poster,
  as it does with Jellyfin. An episode is `Type` `Episode`, with
  `SeriesName`, `ParentIndexNumber` and `IndexNumber` for its media
  player's series, season and episode (and `IndexNumberEnd` for a file of
  two), its still as its poster, and its
  show's backdrop (`ParentBackdropItemId`), which Home Assistant shows. A session playing a work the profile doesn't see
  is listed playing with no `NowPlayingItem`, and its queue leaves the
  work out, so its id isn't listed (pictures load by that id with no
  token). While what plays can't be read, every session is listed with
  no `NowPlayingItem`. The picture comes as `MaxWidth` and `format` ask
  ([Pictures](#pictures)).
- **One server and account in Home Assistant**: for
  `/DisplayPreferences/usersettings?userId={user}&client=emby`, Bosh
  returns the literal `Id` `usersettings`. Jellyfin 12.4 returns a fixed
  UUID. Each stays the same across users, servers and restarts, so Home
  Assistant treats a second account or server with that ID as already
  configured. The sign-in response gives the user ID separately. In
  Home Assistant Core 2026.12.3, after a second account was refused,
  the first entry used the second user's identity and lost the original
  player on both servers. Reloading the entry brought the player back.
  [CLI-33](hand-checks.md#clients) checks this on a household installation.
- **Tested in CI** (`crates/jellyfin/tests/it/home_assistant.rs`, the
  integration's calls replayed as `jellyfin-apiclient-python` 1.21.0
  makes them, headers and bodies included): signing in with a name and
  password, the config entry's id, every session field it reads with the
  type it expects, the now-playing picture's address and the picture,
  seek, pause, unpause, play-pause, stop, play now, play next, add to
  queue, play shuffled, volume, mute and unmute on the web client's
  player, an episode playing with its show, season, number and the
  show's backdrop, browsing a movie library to a
  movie whose file type Python can guess, its stream's address,
  another account's sessions out of reach, and a title the profile
  doesn't see listed playing with no item, neither its id nor its title. Its run in
  Home Assistant itself is in [Apps tested](#apps-tested).
- The [group player check](../docs/jellyfin-clients.md#saved-group-players)
  also runs the built-in integration against two simulated Bosh players.
  Home Assistant counts sessions with a playing item, so the group and
  individual devices reporting playback can each count toward the sensor.
- **Waiting**: music (phase
  5a), for its music libraries and audio streams.
- **Pictures without a token**: as Jellyfin's apps load them, a work's
  pictures open by its id alone, and a session lists the id of what
  plays, so a profile in the account can load the poster of a title
  its limits hide by asking without its token.

## SyncPlay

Bosh reports `Policy.SyncPlayAccess` as `JoinGroups` for an app with video
library access when the coordinator is available. Other callers get `None`.
`GET /SyncPlay/List` lists eligible plays. A connected member keeps
its own group id through a pause or title change.

The [adapter](syncplay.md) exposes Bosh's
[shared join operations](playback.md#joining-a-running-play) through
the app's SyncPlay menu. The play can be on one browser,
one Apple TV over AirPlay or a synchronized selection. The starting
profile chooses Join in the app. The app becomes a player for this
session only. Idle saved groups stay in the remote menu.
[Watch parties](syncplay.md#watch-parties) are a later proposal for
invitation-only entries in that same SyncPlay menu.

See [requests and events](syncplay.md#jellyfin-requests-and-events)
for the protocol and [implementation and acceptance](syncplay.md#implementation-and-acceptance)
for the client checks. Creating a session in a Jellyfin app and
joining it from Bosh comes later. Apps without SyncPlay can still
play independently and use the remote controls they support.

## Not offered

- Administration: the dashboard, changing users and libraries, plugins,
  scheduled tasks, logs.
- jellyfin-web itself: the server's own web client takes its place. An app
  that carries its own copy is answered as any other; what jellyfin-web
  asks beyond what other apps do is mostly administration.
- Jellyfin's Samsung (Tizen) and LG (webOS) apps. The [Tizen app](https://github.com/jellyfin/jellyfin-tizen#build-jellyfin-web)
  bundles jellyfin-web, and hasn't been tried on a TV. The source of
  [Tizen's web runtime](https://github.com/crosswalk-project/crosswalk-tizen)
  turns off the rules on [other origins](#other-origins) for an app's own
  files, and requests replayed with the origins it may name are answered,
  so signing in should work. The [webOS app](https://github.com/jellyfin/jellyfin-webos#usage)
  loads it from the server, which doesn't serve it. Until native apps
  arrive in phase 6b, people can open Bosh in the TV's browser or
  [cast to the TV](casting.md).
- Lyrics, instant mixes, theme songs and videos, intros before a title:
  `/Items/{id}/Intros` lists none.
- Sending or collecting Bosh device downloads through Jellyfin apps.
  Apps can [request their own copies](#downloads).
- Taking over a Live TV connection from a Jellyfin app.
- Jellyfin's grouping of libraries into views.
- Requests and Requests rows for [titles that aren’t here](automation.md#titles-that-arent-here).
  [Moonfin](#moonfin-metadata) can ask for previews by ID. A work with no copy here (wanted, or asked
  for) isn't listed either, apart from a show's missing and to-air
  episodes, given only with `IsMissing=true` ([Shows](#shows)); Similar
  keeps to works here ([catalog.md](catalog.md#more-like-this)).
- Podcasts.

## Security

- Every route checks the token and the profile's access in the catalog's
  queries, as the server's own API does; nothing is filtered after.
- Media source ids and HLS session ids are bearer secrets: random or
  keyed, 128 bits, bound to a sign-in, and ended with it.
- Quick Connect: short-lived single-use codes, limited approvals, approval
  only from the web client with the device shown.
- No server secret, server path, player address or other profile's private
  data in any answer. [Moonfin personal keys](#moonbase-settings) go only
  to that profile on a resolved read.
- Discovery answers only the local network.
- Pages on other origins read what any request could, with a token, a keyed
  address or a title's id: without a token, the server's name, id and
  version, and a title's pictures by its id. They can't sign in or change a
  password ([other origins](#other-origins)).
- A picture made of several titles shows only those that the profile asking,
  or every profile shown it, may see
  ([collections](#collections-playlists-and-editing),
  [libraries](#libraries-covers)).
- Every input is bounded: query sizes, list lengths, body sizes, pictures
  uploaded (at most 20 MiB, re-encoded, as the server's own API takes them).

## Apps tested

The [local server comparison](../docs/jellyfin-comparison.md) exercises the registered methods against
Jellyfin 12.4, including app permissions, reads after writes and playback thresholds. The
[follow-up audit](../docs/jellyfin-audit.md) separates measured differences from the checks
that still need a device. Only a run with an app checks how that app uses the answers.

The [local client results and commands](../docs/jellyfin-clients.md) cover Moonfin Web
3.2.0 and Home Assistant Core 2026.12.3 against both servers. The browser plays
the movie. The check observes the video as well as the integration's state.
[CLI-31 to CLI-33](hand-checks.md#clients) still need the owner, including the
native players, Infuse sync and recovery after a server outage.
[CLI-34 and CLI-35](hand-checks.md#clients) cover Moonfin on native devices
and download progress separately from the [browser checks](../docs/moonbase-compatibility.md).

[CLI-37](hand-checks.md#clients) covers joining through SyncPlay.
[Jellyfin Web 12.4.0 in Chromium on macOS](../bench-results/2026-12-30-mac.md)
joined a Bosh browser, a one-time selection and a saved group through
**SyncPlay → Join group**. Pause, seek, resume and Leave worked with
the default settings. Web hid Next with one item and showed “No groups
available” for an empty list. Advance from Bosh. After a failed join,
Web can still show Leave group. Leave and reopen the list.
Jellyfin Media Player, a paired TV and speaker timing still need checks.
Swiftfin and Infuse are expected to lack the menu, pending device checks.

Apps are checked at three levels. A release says which apps were checked at
which level, and what each can't do is recorded here.

**On devices**, before each release, through signing in (password and
Quick Connect), browsing, playing (direct and converted, HDR where the
device shows it), resuming, Live TV and remote control:

| Platform | Apps |
|---|---|
| Apple TV | Swiftfin, Infuse |
| iPhone, iPad | Swiftfin, Infuse, Streamyfin, Finamp |
| Mac | Jellyfin Media Player, Infuse, Feishin |
| Fire TV (secondary, [practices.md](practices.md#devices)) | Jellyfin for Android TV; Kodi with JellyCon |

Jellyfin for Android TV is the same app on Android TV and Google TV, so Fire
TV stands for those too, apart from what differs in the devices' players.
Infuse, Jellyfin Media Player and Jellyfin for Android TV haven't been
checked yet ([hand checks](hand-checks.md#waiting)).

### The early resume check

In phase 1a, as soon as one movie plays in the browser, a first slice of
this API is checked on the reference Synology and a real Apple TV, in
Swiftfin or Infuse ([PLAN.md](../PLAN.md#phases)): a movie stopped
partway in the web client resumes on the Apple TV at that position;
stopped later in the movie, it resumes in the web client at the new
position. The app and version used are noted in the
release's checks. Phase 1c widens this to the apps and devices above, positions imported
from Plex ([moving-in.md](moving-in.md#watch-state-and-history)), and
the month with Plex turned off.

The Live TV check includes a channel with no connection free: which of
Jellyfin's playback errors each app shows sensibly, and whether it shows
the `DisplayMessage` ([Live TV](#live-tv)). The answer for each app is
recorded here, and the error the server sends is chosen to suit most of
them.

**In CI**, apps' calls replayed against the server in this crate's
tests (`crates/jellyfin/tests/it/`). The answers Swiftfin, Infuse, Moonfin
and Jellyfin Web read (`apps.rs`, `swiftfin.rs`, `remote.rs`,
`live_tv.rs`, `live_recordings.rs`) are checked field by field against the shapes
Jellyfin's own models give (`shapes`, from Jellyfin's OpenAPI document,
which its SDKs are generated from):

- Swiftfin's and Infuse's signing in, finding the movies, playing one and
  its progress shared both ways (`apps.rs`);
- Swiftfin's calls for shows, replayed in CI
  (`crates/jellyfin/tests/it/swiftfin.rs`): a library to a show, its seasons
  and a season's episodes, pictures, playing an episode, Continue
  Watching, Next up, marking played, Latest grouped by show, and a
  limited profile kept from a show its limits hide; its seek previews
  (`Trickplay` on an item and in a list asking for it, a sheet by index,
  the image playlist, and what answers `404`); and its player's: the
  bitrate test, `PlaybackInfo` with each of its players' profiles and a
  subtitle track (a file's own shown from the file, a file beside it and a
  file's own text beside the stream, read at its `DeliveryUrl`, the tracks
  not chosen beside it too, and text named in the stream's playlist for
  AVPlayer), its reports, and `/MediaSegments`;
- Swiftfin's and Jellyfin Web's Live TV calls, replayed in CI
  (`crates/jellyfin/tests/it/live_tv.rs`) over a local M3U playlist, its
  XMLTV guide and MPEG-TS feeds: the view and access, channels paged with
  logos and what's on, the guide by body and by query, recommended,
  playing through `PlaybackInfo` and `/LiveStreams/Open`, a program played
  as Swiftfin plays it (its channel found by `Ids`, opened, and played
  through `PlaybackInfo` as Swiftfin posts it), stopping (the
  connection freed), zapping, no connection free, taken over, a limited
  profile's groups, the channels setting, and 25,000 channels paged;
- their recording calls, replayed in CI
  (`crates/jellyfin/tests/it/live_recordings.rs`) over the same fakes with
  the clock moved by hand: a timer and a series timer made from a
  program's defaults, edited and canceled, programs marked with their
  timers, a conflict shown as the timers' status (moved, then missed),
  a recording under way, a finished one listed, played and deleted like
  any item, and what a profile that doesn't record, a member and an
  administrator each see;
- Home Assistant's calls, as `jellyfin-apiclient-python` makes them
  (`home_assistant.rs`, [Home Assistant](#home-assistant));
- a Google Cast receiver's calls from another origin, as Jellyfin's own
  receiver makes them (`cast_receiver.rs`), each asked first as a browser
  asks: the bitrate test, `PlaybackInfo`, the HLS playlists and a segment,
  subtitles, a file by ranges, a picture, the reports, and what's closed
  to other origins;
- Jellyfin Web's calls that other apps don't make (`jellyfin_web.rs`):
  genres, studios and artists, a genre opened by its id, where a title is
  and what it's in, Home's three rows of what's begun, what it asks to play
  of a genre or a folder, the settings it saves, and what's answered empty;
  and signing in, the socket and a file for a copy opened from a file, by
  each origin it may name;
- Moonfin's and Swiftfin's sessions and remote control (`remote.rs`),
  discovery over real UDP sockets (`discovery.rs`), and apps behind a
  named proxy (`trusted_proxies.rs`).

**Not built yet**, planned for each change to this crate where they apply:

- Android phone apps (Jellyfin for Android, Findroid, Streamyfin) in the
  Android emulator;
- Jellyfin's Kotlin and TypeScript SDKs themselves reading every answer
  into their models;
- Tracearr and WatchState against a test server (with tool tokens);
- Home Assistant's Jellyfin integration, in Home Assistant run in Docker,
  configured against a test server: signing in with a password and an
  app password, its media players following and controlling a session, its
  sensor, browsing, and a title played from its media browser.

**Reported by people who use them**, not checked before a release:
Jellyfin for Roku, Jellyfin's Google Cast
receiver, Symfonium, Plezy, Fladder,
and anything else. The docs say plainly which apps were checked and how.

## Open questions

None.
