# API

Status: **draft**. Expect changes. Built so far, in `crates/api`: the
error shape, the event stream, the headers, the time and body limits,
`/api/v1/server`, the health routes, the OpenAPI document, and signing in
with a password (`/api/v1/auth/…`, `/api/v1/me`), libraries (listing
them, each with how many works at its top the profile sees there, and
for administrators adding and removing them: `/api/v1/libraries`), scanning one and listing its works
(`/api/v1/libraries/{id}/scan` and `/works`, with each
work's poster), a work's chosen picture of a kind
(`/api/v1/works/{id}/artwork/{kind}`, as fetched, cached by its hash,
with the session's cookie), Home's rows (`/api/v1/home`: Continue Watching
and each library's Recently Added), a work with its copies, the tracks
each offers and the profile's place (`/api/v1/works/{id}`, with its
release date, genres, age rating, ids and credits, each audio track's
marks, `audio_description`, `commentary`, `hearing_impaired` and
`original` (the file's mark, else the work's original language,
[playback.md](playback.md#audio)), and each subtitle track's `hearing_impaired` and `commentary`
([scanning.md](scanning.md#reading-a-file)), with `label_marks`, the
marks a track's label names after its language and title, those its
title doesn't already say, in a label's order ([web.md](web.md#the-player)),
the `library` it's in with that library's `language`, `formats`, what
its copies hold, summed up as a show's are below (copies alike in its
main audio's order, newest first), and each copy's
files for administrators), a person with their works the profile can see and
their photo (`/api/v1/people/{id}`, `/photo`), administrators' tools for a
work (its candidates by title or by id, `/api/v1/metadata/candidates`,
with their posters served by Bosh, `/api/v1/metadata/posters/…`, shared
with Needs a match; matching it by hand, `POST /works/{id}/match`, with
the works named alike in its folder when it's waiting; its editable
details, `GET` and `PATCH /works/{id}/fields` (every field sent written all or none); its pictures to choose
from, `GET /works/{id}/artwork` and `/artwork/options/{option}`, and the
choice, `PUT /works/{id}/artwork/{kind}`, or several kinds at once, all
or none, `PATCH /works/{id}/artwork` with `{ "choose": { "poster": id |
null, "backdrop": …, "logo": id | null | "none" } }`, where `"none"`
shows no logo, the title as text (the listing says so with `none`, and
gives each logo its `tone`); and scanning its folder,
`POST /works/{id}/scan`), a show with its facts, credits, order, air
dates and seasons counted (`/api/v1/shows/{id}`, with its `folder` for
administrators while it isn't matched; it and `/works/{id}`
give the facts a page shows below its hero: the `tagline`, `studios` (a
show's networks), `countries`, `original_language`, and the outside score,
`audience_rating` with its `audience_votes` and the `audience_provider` it's
from ([catalog.md](catalog.md#fields)); and the chosen title logo, `logo`, once fetched, and its tone,
`logo_tone`, `light` or `dark`, once read: over dark art a client shows
the title as text in place of a dark logo; so do the cards of rows that
show a backdrop, Home's carousel and Continue Watching, an episode's its
show's,
[catalog.md](catalog.md#artwork); a show's also gives `formats`, what
its episodes' copies the profile may see hold, each different one once:
their `pictures` (size and dynamic range), their main audio's languages
and channels (`audio`, neither commentary nor audio description; the
original's first, the file's mark or else the show's original language,
then the default's, then by place in the file, the newest copy's first) and
whether any has an `audio_description`, read from each copy's first file
in one query, for its page's Picture and sound). After checking access,
work and show pages read independent details up to three at a time and
fetch the poster, backdrop and logo together. The show query groups
audio tracks by the fields above, including the title and whether the
file marks any audio original, before making the track objects. It
reads the current probes on each visit. The API also gives a season's episodes,
with their numbers, air dates, stills, copies and the profile's place
(`/api/v1/shows/{id}/seasons/{number}`; an episode is a work, so
`/works/{id}` has its guest stars and copies), the candidates of a show
(`kind=show`, and TheTVDB ids for one) and its match by hand, a show's
seasons on its card, and an episode found by search with its show and
number, the profile's
place and watched state in listings, marking a work watched or unwatched
(`PUT /api/v1/works/{id}/watched`) and taking it off Continue Watching
(`PUT /api/v1/works/{id}/hidden`), each with Undo by sending the state
before it back (the answer's `was_watched` and `undo`, or
`was_hidden`; an Undo is refused once the mark has changed since, even
back to what it was), and
the `work_changed` event for each change to the profile's data on a
work, searching works
by their names and people by theirs (`/api/v1/search`), the folders on the
server's computer to make them from (`/api/v1/folders`), changing a
library, its folders and the shared order (`PATCH /api/v1/libraries/{id}`,
where a language or country sent as `null` follows the server's again;
`/locations`, `PUT /api/v1/libraries/order`), a library's scan as it runs
(`GET /api/v1/libraries/{id}/scan`, for anyone signed in), and for
administrators scanning or forgetting one of its folders
(`/locations/{location}/scan`, `/forget`, `/forget-missing`), forgetting a
title's files that can't play (`/api/v1/works/{id}/unplayable`, `/forget`;
a copy and a file say why they can't play, `unavailable`: `missing` or
`offline`), the movies and shows waiting for a match
and owning one (`/api/v1/libraries/needs-match`, `/{work}/own`; searching,
looking up and choosing are the shared routes above; each says when it
waits for a metadata provider, `waiting_for`), the close calls, each a
movie's copy or a show (`/api/v1/libraries/close-calls`, `/{call}/right`,
`/{call}/match`), and the files with problems
(`/api/v1/libraries/problems`, `/{file}/retry`), the server's name, language
and country (`/api/v1/server/settings`, saved together or not at all), how
it plays (`/api/v1/playback/settings`), the integrations
(`/api/v1/integrations`) and changing a connection
(`PATCH /api/v1/connections/{id}`, which answers why one that doesn't open
didn't once it's put back, without waiting for it to open again), the
`library_changed` event, remote control's socket for the server's own
players (`/api/v1/remote`, [below](#remote-control)), [saved device groups](#saved-device-groups), [synchronized sessions](#synchronized-sessions), backups and
restoring for administrators (`/api/v1/server/backups`: the list, Back up
now, `/settings`, `/passphrase`, `/{id}/check`, `/uploads` and `/restore`,
with the `backups_changed` event; and on a new server, with the setup
code, `/api/v1/auth/setup/backups` and `/restore`, and
`/api/v1/auth/setup/keys` for a backup copied into place,
[ops.md](ops.md#restoring)), and serving the web
client with its `Content-Security-Policy`. Since phase 1b, also: marking
a show or a season watched (`/api/v1/shows/{id}/watched`,
`/seasons/{number}/watched`); the playback queue
(`/api/v1/playback/{session}/queue`, with shuffle and moves); Activity's
sessions, stopping one, the queue of converted downloads, the server's
numbers, the dashboard and history (`/api/v1/activity/…`), the job queue's routes (`/api/v1/jobs`, pausing
and resuming a kind, run now, cancel; what background work did:
`/api/v1/jobs/kinds`, `/runs`, `/stats` and `/busy`) and how long plays are kept
(`/api/v1/server/history`); app passwords and the apps signed in
(`/api/v1/account/…`), Quick Connect's approval (`/api/v1/quick-connect/…`)
and Settings → Other apps (`/api/v1/other-apps/settings`); collecting
[verified chunks](#media-addresses) during conversion; and Live TV
(`/api/v1/live/…`: providers, guides, the lineup, groups, channels, the
guide, watching, rules, the schedule and recordings,
[live.md](live.md#as-built); a channel's `logo_plate`, `dark`, `light`,
`panel` or `mid`, says which plate its logo sits on, [live.md](live.md#logos));
and profile history, preferences and web push (`/api/v1/notifications`,
[notifications.md](notifications.md#the-api), its messages
[below](#web-push-messages)). The [automation routes](automation.md#the-api)
cover requests, wants, titles outside the library and import targets.
Meets API-1 to API-3 in the [overview](overview.md#api-api).

The server's own HTTP API: what the web client uses in version 1, what the
native apps and extensions use later. This page sets the conventions every
route follows; the routes themselves are specified with the part they
belong to (catalog, playback, Live TV…), and all of them are listed in the
OpenAPI document. Jellyfin's apps use a different API
([jellyfin.md](jellyfin.md)), which never shapes this one.

Contents: [Basics](#basics) · [Versions](#versions) · [Types](#types) ·
[Signing in](#signing-in) · [Scopes](#scopes) · [Errors](#errors) ·
[Listings](#listings) · [Screens the server
composes](#screens-the-server-composes) · [Media
addresses](#media-addresses) · [Events](#events) · [Web push
messages](#web-push-messages) · [Remote control](#remote-control) · [Languages](#languages) · [Caching](#caching) ·
[Limits](#limits) · [Headers](#headers) · [The OpenAPI
document](#the-openapi-document) · [Box sets](#box-sets) · [Collections](#collections) · [Route families](#route-families) · [Open
questions](#open-questions)

The public `GET /api/v1/server/sign-in-art` returns one small backdrop
or 204 when disabled (the default) or unavailable. It accepts no choice
of title. Administrators control `sign_in_art` in `/server/settings`.
`PUT /api/v1/server/setup` names the steps it changes in `changed`.
Only those steps take their done or skipped state from this write.
Changing the step excluded by How to start requires changing `start`
in the same write, so a stale page cannot switch paths. Finished
progress stays fixed.

## Basics

- Application routes use `/api/v1`. See [Route families](#route-families) for the health
  and away-check routes outside that prefix. Unknown paths under `/api` answer `404`
  in this API's error shape.
- Requests and answers are JSON with `snake_case` keys, unless a route
  says otherwise (media, pictures, the event stream).
- `GET` reads and changes nothing; `POST` makes or acts; `PATCH` changes
  some fields of a thing; `PUT` replaces a thing or a setting whole;
  `DELETE` removes.
- Optional fields are left out when they have no value: a missing field
  means `null`. A field a client doesn't know is ignored.
- A `PATCH` body names only what changes; `null` clears a field that can be
  cleared.
- **Planned:** an optional `Idempotency-Key` on creation requests would return
  the first answer for the same key within 24 hours. Clients cannot rely
  on that header to prevent duplicates today.

## Versions

- **Until the first release**, the web client served with the server is
  `v1`'s only client, so `v1` changes with it: a field kept only for an
  older meaning goes, and the client and the demo change in the same pull
  request ([practices.md](practices.md#the-database)). From the first
  release on, the rules below hold.
- `v1` changes only by adding: new routes, new optional request fields,
  new answer fields, new values in lists a client is told to expect more
  of (row types, event types, error codes). Clients ignore what they don't
  know.
- Anything else (removing or renaming a field, changing its meaning or
  type) waits for `v2`, which runs beside `v1` for at least a year.
- Fields and routes on their way out are marked `deprecated` in the
  OpenAPI document and answer with a `Deprecation` header for at least two
  releases before `v2` drops them.
- `GET /api/v1/server` (public) says the server's version, the commit it
  was built from (`commit`, its first nine characters, as public as the
  version; left out of a build that didn't know it), the API versions
  it answers, its id, name and language (Settings → Server's, which a
  profile with none of its own reads titles in), and what it offers (features turned off,
  such as video conversion or Live TV), so a client can adapt.

## Types

| Type | Written as |
|---|---|
| Id | A UUIDv7 as a string: `"0193b2d4-7c1e-7a51-9f0e-3c2a1b4d5e6f"` |
| Time | RFC 3339 in UTC: `"2026-11-22T19:04:11Z"` |
| Date (no time) | `"2026-11-22"` |
| Duration, position | Milliseconds, as an integer |
| Size | Bytes, as an integer |
| Language | A BCP 47 tag: `"en"`, `"fr"`, `"zh-Hant"` |
| Money, ratings | Never floats where exact values matter: ratings are integers 1 to 10 |
| Picture | A [media address](#media-addresses) with its width and height, and a hash for caching |
| Enum | A lowercase `snake_case` string; lists of values say whether more may come |

## Signing in

| Client | How | Token goes |
|---|---|---|
| The web client | Name and password at `POST /api/v1/auth/sign-in`, with `POST /api/v1/auth/two-step` when required, or a passkey through `POST /api/v1/auth/passkey/challenge` and `POST /api/v1/auth/passkey`; or the single sign-on provider, from `GET /api/v1/auth/sso/start` to its callback (`/api/v1/auth/sso/callback`); or, in a browser straight on the server's tailnet, Tailscale's `whois`, at `POST /api/v1/auth/tailscale/sign-in` ([accounts.md](accounts.md#single-sign-on)) | An `HttpOnly`, `SameSite=Lax` cookie the page's scripts can't read: `__Host-bosh_session`, `Secure`, when the page is on HTTPS; `bosh_session` over plain HTTP ([accounts.md](accounts.md#sessions)) |
| Native apps (later) | OAuth 2.1 with PKCE, through the web client's consent page; TVs with the device code flow | `Authorization: Bearer` only |
| Extensions and tools (planned) | A token made in the web client (Apps and devices → New token), with chosen scopes | `Authorization: Bearer` only |

- The web client's sessions are listed in the web client and can be ended
  there; each session is one device's.
- A cookie-signed request that changes something must carry the
  `X-Requested-With: web` header (which another site's page can't send
  without the server agreeing first), as well as the cookie's own
  `SameSite`; this stops cross-site requests.
- Tokens for the Jellyfin- or Plex-compatible API open nothing here: `401`,
  with a message that says which API they are for.
- A token is for one profile of one account. Switching profile in the web
  client changes the session's profile; an app's token is for the profile
  that approved it.
- Signing out (`POST /api/v1/auth/sign-out`) and switching profile
  (`POST /api/v1/auth/switch`) take what the player was playing and where
  it stopped (`"playback": { "id", "position_ms" }`), and write it as a
  stop report would: after either, the player's own stop report is
  refused. A switch also takes the downloads the profile before removed
  with Undo still offered (`removed`; `canceled` for those that stay if
  they've reached their device), and cancels them as that profile
  ([accounts.md](accounts.md#switching-profile)).
- Who is signed in (`GET /api/v1/me`, and every sign-in's and switch's
  answer) carries the profile's picture, and the server as they see it:
  the owner's name, for the words that name who runs it, and its country,
  where age ratings' countries start. It carries a fingerprint of what
  the profile's limits let it see, too (`profile.limits`), which changes
  whenever they do ([web.md](web.md#kept-screens)), and whether it may
  keep converted downloads (`profile.downloads`: its limits allow
  downloads and conversion, and the server makes them;
  [web.md](web.md#offline-downloads)), and whether the request came from
  the home network (`server.home`), told as playing tells it
  ([playback.md](playback.md#automatic): a private, link-local,
  unique-local or this computer's address, or one in the server's own
  networks (its global IPv6 prefix) or of its own addresses (its Tailscale
  one), or a direct Tailscale endpoint on the home network. Behind a
  named proxy the client's address decides. An unnamed proxy's forwarded
  requests count as away), so the web
  client plays a download kept on the device away from home.
- [Account email](accounts.md#account-email) is optional at `POST /auth/setup`
  and `POST /accounts` (field `email`). Only the main profile can read
  `GET /account/email` or post an action there. `set`, `discard` and
  `remove` require fresh proof. For a provider, start the single sign-on
  flow with purpose `email` and return to `/account/email`. `resend` uses the stored pending address.
  `POST /account/email/verify` takes the link fragment as `token` in the
  body. `confirm: false` checks it, `confirm: true` spends it. A stale or
  unrelated link returns a null address.
- Single sign-on ([accounts.md](accounts.md#single-sign-on)): the ways
  in, `GET /api/v1/auth/sso` (each with `here`, whether the page is at
  the saved address); signing in, `GET /api/v1/auth/sso/start`; linking,
  confirming, accepting an invitation and the owner's try,
  `POST /api/v1/auth/sso/start` (`purpose`), answered with the provider's
  address to go to (past 30 starts of signing in or accepting an
  invitation from an address in 10 minutes, the `POST` answers `429`
  with `Retry-After`, and the link goes back to the sign-in page with
  `sso=too_many`); the callback, `/api/v1/auth/sso/callback`, which
  sends the browser on with `sso` in its query (`linked`, `confirmed`,
  `tried`, `join`, or why it was refused: `expired`, `refused`, `denied`,
  `unreachable`, `off`, `not_linked`, `not_in_group`, `taken`,
  `already_linked`, `disabled`, `not_this_account`, `not_fresh`,
  `invitation_gone`; or `two_step`, on the sign-in page, which asks for
  the second step); the sign-in name an invitation accepted through the
  provider waits for, `GET`/`POST /api/v1/auth/sso/join`; and what a try
  read, `GET /api/v1/auth/sso/tried`. Account → Sign-in is
  `/account/sign-in` and `DELETE /account/sign-in/links/{provider}`
  (`?sign_out=true` signs out the sessions it signed in);
  administrators' are `/accounts/{id}/links/…`; the provider's settings,
  the owner's to change, `/sign-in/providers/oidc` (`PUT` checks and
  saves, `PATCH` changes its choices, `DELETE` removes it, `POST …/check`
  asks it again; `set_by` says when the server's environment sets it,
  `only_way_in_for` who can't sign in without it, and `stranded`, beside
  the provider, who can't sign in as theirs isn't used now). Refusals'
  `details.reason`: `sso_wrong_address` (with `address`), `sso_off`,
  `already_linked`, `not_linked`, `linked_elsewhere`, `issuer_change`
  (with `linked` and `only_way_in_for`), `set_by_environment`,
  `anyone_unconfirmed`,
  `only_way_in`, `no_password` (409), `confirm_through_provider` (403),
  and, for the provider's settings, `unreachable`, `wrong_issuer` and
  `not_secure` (422), or `turned_down` and `refused` (409).
- Tailscale sign-in ([accounts.md](accounts.md#tailscale)),
  answered only for a browser straight on the server's tailnet (no
  proxy, no forwarded headers, the tailnet `Origin`); each route that
  asks `tailscaled` is a `POST`, as a browser sends `Origin` only then.
  Who the device is, `POST /api/v1/auth/tailscale/device` (`state`:
  `linked`, `unlinked`, `tagged`, `shared_in`, `routes` or `away`, with
  the login and the linked account's profile; `404` with `tailscale_off`
  when it's off); signing in, `POST /api/v1/auth/tailscale/sign-in`;
  linking, `POST /api/v1/account/sign-in/tailscale`; accepting an
  invitation, `POST /api/v1/auth/invitations/accept` with
  `tailscale: true` (a password is still chosen); the owner's settings,
  `GET`/`PATCH /api/v1/sign-in/providers/tailscale` (`enabled`; `moved`
  when Tailscale is on another tailnet than it was turned on for). Refusals'
  `details.reason` (409): `tailscale_off`, `tailscale_not_direct`,
  `tailscale_not_linked` (with `login`), `tailscale_tagged`,
  `tailscale_shared_in`, `tailscale_routes`, `tailscale_unreachable`,
  `disabled`, `linked_elsewhere` and `already_linked`.
- Two-step sign-in ([accounts.md](accounts.md#two-step-sign-in)): a
  right password (or a provider's sign-in without its own second factor,
  or Tailscale's) for an account whose two-step is on answers `two_step`
  (401, `details.ways`: `totp`, `passkey` and `recovery`, as the account
  has them; `details.stopped` when the app's codes stopped) and sets the
  `bosh_two_step` cookie (`HttpOnly`, `SameSite=Lax`, 10 minutes;
  `__Host-bosh_two_step`, `Secure`, when the page is on HTTPS, as the
  session's is) rather than the session's; a provider's callback goes to `/sign-in?sso=two_step`
  with it. `GET /api/v1/auth/two-step` says what can follow;
  `POST /api/v1/auth/two-step` (`code`) takes the second step, answering as
  a sign-in does, with `recovery_codes_left` when a recovery code was used,
  `stopped`, and, after a provider's sign-in, the `return_to` it started
  with, and clears the cookie. Wrong codes answer `wrong_code`;
  5 in 15 minutes, `429` with `details.reason` `two_step_locked`; a
  ticket that's gone, `401` with `two_step_expired`. The account's own:
  `GET /api/v1/account/two-step`; setting the app up,
  `POST /api/v1/account/two-step/app` (`password`, `code`: the secret, its
  `otpauth://` address and when it expires) then `PUT` with its first
  code (`recovery_codes` when it turned on); new recovery codes,
  `POST /api/v1/account/two-step/recovery-codes`; off,
  `POST /api/v1/account/two-step/off`, both with `password` and `code`.
  An administrator's, `POST /api/v1/accounts/{id}/two-step/off`
  (`remove_passkeys`, false unless given). Routes
  that ask for the password again (confirming, changing it, handing over
  ownership) take `code` too, where two-step is on, or `passkey`.
- Passkeys ([accounts.md](accounts.md#passkeys)): every ceremony is a
  challenge from the server, the options for `navigator.credentials`
  (`publicKey`, as WebAuthn's JSON), then the browser's answer
  (`PublicKeyCredential`, as JSON) within 5 minutes. Signing in by
  itself, `POST /api/v1/auth/passkey/challenge` (public: an `id` and the
  options, with `mediation` `conditional` for the name field's autofill)
  then `POST /api/v1/auth/passkey` (`id`, `credential`), answering as a
  sign-in does. The second step, `POST /api/v1/auth/two-step/passkey`
  (with the two-step cookie) then `POST /api/v1/auth/two-step` with
  `passkey`. The session's own, for confirming, the second step of the
  account's changes and turning two-step on with passkeys:
  `POST /api/v1/account/passkeys/challenge`, then `passkey` in the change
  (`POST /api/v1/auth/confirm` takes it without the password). The
  account's: `GET /api/v1/account/passkeys` (each one's name, the browser's id of it, the name it
  was made at, whether it works here, when added and last used; where
  passkeys belong); adding, `POST /api/v1/account/passkeys/options`
  (`password`, and `code` or `passkey` where two-step is on) then
  `POST /api/v1/account/passkeys` (`credential`, `name`; `recovery_codes`
  when it turned two-step on); `PATCH` and `DELETE
  /api/v1/account/passkeys/{id}` (removing answers 204, or
  `last_second_step` for the last of an account whose only second step is
  passkeys). Turning two-step on with passkeys alone,
  `POST /api/v1/account/two-step/passkeys` (`password`, `passkey`),
  answers the recovery codes; and recovery codes waiting to be shown (an
  account whose passkeys met Require), `POST
  /api/v1/account/two-step/recovery-codes/due`. Refused answers are
  `passkey_refused`; conflicts are `conflict` with `details.reason`
  `passkeys_not_set_up`, `no_passkeys`, `too_many_passkeys`,
  `passkey_added`, `last_second_step` or `recovery_codes_not_due`.
- How people sign in: `GET /api/v1/auth/sign-in-options` (public:
  `password`, `owner_password` when it's off but this request is from the
  home network, `home`, and `passkeys`: the address and name passkeys
  belong to, and `here` when this request came to it); the settings, `GET`/`PATCH
  /api/v1/sign-in/settings` (`two_step_required`, for an administrator
  with a second step, `no_second_step` otherwise; `password_sign_in`, the
  owner's, refused with `sso_off` while the provider is off and
  `password_only`, with `accounts`, while any other account has only a
  password; `passkeys_address`, the owner's, the address passkeys belong
  to, refused with `passkeys_address` where passkeys can't work, and
  `passkeys_made_at`, how many were made at each name). While password sign-in is off, password sign-ins answer `forbidden` with
  `password_sign_in_off` (but the owner's from home), and so do accepting
  an invitation with a password and making an account with one. The
  settings' lists of accounts (`without_second_step`, `password_only`)
  name each by its main profile, as people know it. An account
  (`GET /api/v1/accounts/{id}`) says `two_step_required` when the server
  requires it of that account. Who is
  signed in carries `account.two_step_setup_needed` (the session reaches
  little else until it's set up: `forbidden`, `two_step_setup_needed`),
  `account.second_step` and `account.two_step_offer`.
- Accounts, profiles, PINs, two-step sign-in, sessions, app tokens and
  their lifetimes are specified in [accounts.md](accounts.md).

## Scopes

Each route says who may call it, in the OpenAPI document (`x-access`):

| Access | May call |
|---|---|
| `public` | Anyone, without a token |
| `key` | Anyone with its address, which holds a key made for it (a stream, a download, a webhook); no token |
| `session` | The web client's session only; no app's token |
| `manager_session` | Administrators' web client sessions, without confirming administration: what they do outside Settings (a title's details and pictures, Needs a match, collections, Home's rows); no token |
| `own_or_admin_session` | The web client's session for its own account, or its own profile's playback queue; for another's, an administrator's with administration confirmed; no token |
| A scope (`library`, `play`, `lists`, `live`, `requests`, `remote`, `profiles`, `activity`, `manage`, `server`) | The web client's session, and an app's or tool's token with that scope |
| `admin` | Administrators' web client sessions with administration confirmed, and only tokens with the `server` scope on an administrator's profile, on the routes that scope opens |
| `admin_session` | Administrators' web client sessions with administration confirmed only; no token, whatever its scopes ([accounts.md](accounts.md#scopes)) |

- `session` says a session is needed, not that every profile's will do:
  what a route opens to some only (its account's main profile, or an
  administrator for another's) is in its description and its `403`. So is
  what `manager_session`, `own_or_admin_session` and `admin_session` leave
  to some of those they name (the owner, or an account's main profile).
- A test (`crates/api/tests/it/access.rs`) asks every route as no one, as a
  member and as an administrator who hasn't confirmed administration, and
  fails where the handler and the document differ. It asks again with
  administration confirmed, which has to get an administrator past the
  check of what's for administrators (the owner alone, where it's the
  owner's) and open nothing more to a member. Its server has every part
  the routes ask for, with stand-ins for what's outside it, so one that
  answers `unavailable` there fails too.
- What each scope opens, and which never go to an app (an account's own
  password, two-step, devices and app tokens; the server's secrets), is in
  [accounts.md](accounts.md).
- A token refused for its scopes answers `403 insufficient_scope`, with
  `WWW-Authenticate: Bearer error="insufficient_scope", scope="…"` naming
  the scope that would open it.
- Access to libraries, Live TV and its groups, and age limits apply on top
  of scopes, inside the catalog's queries
  ([catalog.md](catalog.md#access)): what a profile may not see answers as
  if it didn't exist (`404`, and left out of lists and counts).

## Errors

Every answer that isn't a success carries:

```json
{
  "code": "not_found",
  "message": "That title isn't in your libraries.",
  "details": { "id": "0193b2d4-…" },
  "request_id": "0d4c2f5e-8a61-4b1e-9f2a-3c7d5e6f7a8b"
}
```

- `code` is stable and listed in the OpenAPI document; clients decide by it.
  A part's spec may add codes of its own (`not_playable`, `not_castable`),
  each with one of the statuses below.
- `message` is in the request's [language](#languages), for showing to
  people; clients never parse it.
- `details` holds what the code says it holds (the field that failed, the
  connections in use, when to try again).
- A value the catalog refuses (a rating out of range, an Undo out of
  date, a rule it can't use) is `invalid` (422) wherever it's sent, with
  the field or the rule's place in `details`; `bad_request` (400) is for
  a request that can't be read at all.
- `request_id` is the request's id, as its log lines carry it
  ([ops.md](ops.md#logs)).
- A `404` or `5xx` without a `code` is something else's at Bosh's address,
  such as a proxy's own page while Bosh is down: clients take it for no
  answer.
- Validation errors list every field that failed: `"details": { "fields": [{
  "field": "name", "code": "too_long", "max": 100 }] }`.

| Code | Status | When |
|---|---|---|
| `bad_request` | 400 | The request is malformed |
| `invalid` | 422 | Fields failed their checks; `details.fields` says which; `details.reason` `still_stopping` when a recording can't be put back until its stop finishes, `recording_ended` when there's nothing left to stop |
| `rule_unreadable` | 422 | A smart collection or playlist can't be made a list, as this version of the server can't read its rule ([catalog.md](catalog.md#smart-rules)) |
| `unauthorized` | 401 | No token, or it ended; `details.reason` `server_restored` when a restore ended the session, `two_step_required` when requiring two-step sign-in did, `two_step_expired` when no sign-in waits for its second step |
| `two_step` | 401 | The password was right, and the sign-in waits for its second step; `details.ways` says what can follow |
| `wrong_code` | 422 | A two-step code isn't taken; `details.reason`: `needed` (with `ways`), `wrong`, `used`, `stopped` or `unreadable` |
| `passkey_refused` | 422 | A passkey's answer isn't taken; `details.reason`: `gone` (no challenge waits for it: none asked, it expired or was answered), `unknown` (no account here has it, or it was made at a name passkeys no longer belong to) or `failed` (its signature, origin, name or counter is wrong) |
| `forbidden` | 403 | Signed in, but not allowed; `details.reason` may say why (`owner_only`, `main_profile_only`, …) |
| `insufficient_scope` | 403 | The token's scopes don't open the route |
| `wrong_password` | 422 | The account's password, asked again (confirming, handing over ownership, changing it), is wrong |
| `pin_needed` | 403 | Switching to the profile asks for its PIN ([accounts.md](accounts.md#switching-profile)) |
| `wrong_pin` | 422 | The PIN is wrong: a profile's, or not the one a casting device shows |
| `pin_locked` | 403 | 100 wrong PINs in a row: it works again once it's set again |
| `confirmation_required` | 403 | Administration needs the account's password, a passkey or a single sign-on sign-in again ([accounts.md](accounts.md#confirming-for-administration)); `POST /api/v1/auth/confirm` confirms |
| `not_found` | 404 | Not there, or not the profile's to see |
| `method_not_allowed` | 405 | The route doesn't take that method |
| `profile_switched` | 409 | The session is on another profile than the one the request names ([The profile a request is for](#the-profile-a-request-is-for)); nothing was read or changed |
| `conflict` | 409 | The thing changed meanwhile, or the action can't happen now (`details` says why: every Live TV connection in use, say) |
| `gone` | 410 | A session or stream that was ended (taken over, stopped from elsewhere) |
| `precondition_failed` | 412 | `If-Match` didn't match |
| `too_large` | 413 | The request's body is over the route's [limit](#limits) |
| `too_many_requests` | 429 | Attempt limits or rate limits; `Retry-After` says when |
| `backup_damaged` | 422 | The file isn't a Bosh backup, or it's damaged; `details.problem` says what was found ([ops.md](ops.md#restoring)) |
| `backup_newer` | 422 | The backup is from a newer version; `details.version` says which |
| `passphrase_needed` | 422 | The backup holds the server's keys: its passphrase, or `without_keys`, is needed |
| `wrong_passphrase` | 422 | The passphrase doesn't open the backup's keys |
| `internal` | 500 | |
| `unavailable` | 503 | Starting, shutting down, or a part it needs is down (the transcoder) |
| `other_profile` | 403 | Remote control: the player is on another profile of the account ([Remote control](#remote-control)) |
| `not_supported` | 422 | Remote control: the target can't be told that |
| `on_the_internet` | 409 | Trusting a reverse proxy on the internet needs the owner's confirmation, sent with the request; `details.networks` says which ([remote.md](remote.md#named-proxies)) |

## Listings

Every list is paged the same way, by **keyset** (the catalog's indexes,
[catalog.md](catalog.md#storage)), never by offset:

```
GET /api/v1/libraries/{id}/works?sort=added&descending=true&genre=Drama&watch=not_started&limit=60
```

```json
{
  "items": [ { "id": "…", "kind": "movie", "title": "Heat", "…": "…" } ],
  "next": "eyJ2IjoiMjAyNi0xMS0wMlQxOTowNDoxMVoiLCJpIjoiMDE5M2IyZDQifQ",
  "total": 1284
}
```

- `limit`: 1 to 200, default 50. Outside that is `400`
  `paging.badLimit`; an `after` that isn't one of the list's places is
  `400` `paging.badAfter`.
- `next` is opaque; passing it as `after` gives the next page. No `next`
  means the end. A page stays correct while things change: nothing is
  skipped or shown twice. A place is the last item's id and its sort keys
  (the last read's, where some read aren't listed), nothing more: every
  page is read with the asker's own access, so a made-up place shows
  nothing a profile can't already see.
- **Lists in their own order** (a playlist's entries, a collection's works
  in its order) carry on from where the place's item now stands, so a move
  or a removal above it doesn't skip or repeat; a place whose item has gone
  carries on from where it stood. A rule sorted at random pages through the
  day's shuffle (the day in the server's time zone), which changes when what
  the rule finds does.
- Paged so: a library's works, letters aside; My List; watch history;
  needs a match and close calls; problems; Live TV recordings; a library's
  box sets and collections; a collection's works; a playlist's entries.
- **Whole lists**, on purpose, each small by nature:
  - accounts, profiles, sessions, apps, invitations: a household's worth;
  - libraries, their folders, labels, rating systems, genres, Home's rows:
    a handful each, set by administrators;
  - a profile's playlists and an account's device groups: at most 500 each;
  - connections, integrations, metadata candidates, network devices: a
    handful, or a provider's few answers;
  - trusted proxies: at most 64;
  - Live TV's rules, providers, groups and guides: set by hand, a few each;
    `/live/schedule` is a window of at most 15 days, at most 500;
  - Live TV's channels, guide and lineup page with `cursor` rather than
    `after`, from before this was settled;
  - a background kind's failures: the latest 200, with the total;
  - activity's sessions and what's being sent: what's happening now.
- `total` counts every match; it's given where the catalog keeps the count
  or it is cheap, and left out otherwise (`total_estimate` may say about how
  many).
- **Library order**: `GET /libraries/{id}/works` takes `sort` (default
  `title`) and `descending` (default false). The choices are `title`, `year`,
  `released`, `latest_episode`, `added`, `audience_rating`, `critic_rating`,
  `content_rating`, `duration`, `times_watched`, `last_watched` and `random`
  ([catalog order](catalog.md#libraries)).
- **Jumping**: `GET /libraries/{id}/letters` takes the same sort, direction
  and filters. It returns an array of `{ "value": "M", "count": 12 }` in
  listing order. Title order includes # and A to Z, even when empty.
  Year, release date, latest episode, date added and last watched give the
  years present.
  Other orders give an empty array. Ask for `include_stops=true` on
  `/works` to get the same array as `stops` alongside any page. It counts
  all matches, including those outside the page. Otherwise the field is absent.
  On `/works`, pass a value as `from`
  (encode # as `%23`) for the first match at or past that stop in this
  direction. Date sorts also accept `YYYY-MM-DD`. The page's `start` counts
  the matches before it. Pass its `previous` as `before` to read the page
  above it, still in listing order. Choose at most one of `from`, `before`
  and `after`. A bad sort, date, letter or combination gives 400.
- **Filters**: a library's works take `genre` (as `GET
  /api/v1/libraries/{id}/genres` names it), `watch` (`not_started`,
  `started` or `watched`) and `available`. A parameter the
  route doesn't know is ignored.
- **Sorts and filters from the server (planned)**: `GET
  /api/v1/libraries/{id}/browse` describes the available
  sorts (with their names in the request's language), the filters (with
  their kind: choice, range, toggle, text) and each choice's values with
  counts. A client draws the filter bar from it, so a new filter needs no
  client change.
- **Fields**: list items are summaries (what a poster or row needs);
  `GET` on the thing gives the whole of it. `fields=` asks for named extra
  fields on list items where the route offers them.

## Screens the server composes

Rows and sections are the server's, so every client shows the same, and a
new row needs no client change beyond drawing its type:

- Library lists, including the shared order, return `scan_kinds` in catalog
  order even when the list is empty. These are the kinds the scanner can
  read (currently `movies` and `shows`). Other kinds remain valid for stored
  libraries and API clients.
- `GET /api/v1/libraries` may include a boolean `resume_layout` for Home
  and on each video library for Recommended. It predicts a Continue Watching
  row from the profile's accessible cards. Hidden libraries don't lead Home.
  The server keeps a sample for up to 30 seconds, until the
  profile's data or its access changes. It omits uncertain results
  when the sample fills, can't be read or takes over 100 ms, and keeps a
  late sample for the next request.
- A listing's unavailable work with copies gives `unavailable`: `missing`
  when every copy has a missing file, `offline` when all could play once
  their folders return, `mixed` when it has both, and nothing when neither
  is why (a stack whose discs skip a number). Only copies the profile
  sees count.
- `GET /api/v1/home` answers rows in order
  ([catalog.md](catalog.md#home-and-rows): Continue Watching, Because you
  watched, Coming soon, My List, Live TV now, the collections
  administrators put on Home, …), each with its type, title in the
  request's language, first items, and the address of its whole list
  where it has one. It also returns up to six `featured` arrivals
  ([Home's carousel](catalog.md#homes-carousel)) with
  their work, library ID, and latest added season where applicable.
  From RQ9 (built in RQ10), two row types more: `because_you_watched`,
  whose `title` names the work it's from (also given as `from`, the
  work's id) and whose items are works' cards; and `coming_soon`, whose
  `episodes` are each an `id` (the episode's), its show's card (`show`,
  with its backdrop), its `still` where it has one, `season`, `number`,
  `title` and `airs` (the date, by the server's
  time zone), its items empty. Neither has a whole list, and neither
  ever holds a title that isn't here.
- `GET /api/v1/libraries/{id}/home` returns the rows for one library.
- `GET /api/v1/requests/rows` (RQ9, built in RQ10) answers Requests' rows
  of titles that aren't here ([catalog.md](catalog.md#requests-rows)),
  in order, each with its type (`trending`, `popular`, `cinemas`,
  `like_requested`), title in the request's language and titles, each a
  reference's card (and `out`, the release date, on Coming to cinemas),
  and (RQ12) `more`, whether its whole list holds more than the row;
  an empty list for a profile that may not request titles that aren't
  here, while TMDB isn't connected (yesterday's lists aren't shown),
  and while there's nothing to show. Whether TMDB is connected is said
  once (RQ13), in `GET /api/v1/requests/options`' `not_here`: `off` for
  a profile not shown titles that aren't here, `no_tmdb` for one that
  would be but for TMDB's connection, `on` otherwise; Search everywhere
  and Requests both go by it, so an empty page can say it needs a key
  rather than that its lists are to come.
  `GET /api/v1/requests/rows/{kind}` (RQ12) answers a row's See all: the
  same kind and title, and its whole list's titles by the
  row's rules, in the list's own order, at most 100 (60 of
  `like_requested`), unpaged, and empty rather than missing when every
  one is here or requested, or while TMDB isn't connected; not found for a kind there isn't and for a
  profile that may not request titles that aren't here. Requests' rows
  replace Discover's
  `GET /api/v1/discover` and `GET /api/v1/discover/shown` (built in
  RQ6), which went in RQ10: Requests' place in the navigation is decided as
  before, by whether the profile may request or has requests.
- A row type a client doesn't know is skipped by it; row types are listed
  in the OpenAPI document as a list that grows.
- What a work's page shows (seasons, extras, related, cast, copies to
  choose from) comes with the work, in order.

## Media addresses

Players (the `<video>` element, hls.js, external players, the transcoder's
playlists, casting receivers) fetch media without setting headers, so
what they fetch is reached by **keyed addresses**:

- A stream, its subtitles and its seek-preview sheets are at
  `/streams/{key}/…`, a cast's too, since a cast is a playback session;
  `/cast/streams/{key}/…` holds only the subtitled playlists AirPlay
  devices fetch; a Live TV channel's stream is at `/live/streams/{key}/…`.
  The key is random, made for one session and held with it in memory, not
  signed with `secret.key` ([playback.md](playback.md#streams)): it ends
  with the session, and a restart ends them all.
- A keyed address gives only what it names, to anyone holding it, while
  its key lasts: a stream's with its session, a download's for 24 hours
  (below). It never opens anything else.
- A converted download's file and subtitles are at
  `/downloads/{key}/…`, with a random key stored only as its SHA-256,
  a new one given at each check-in of the device's, each lasting 24
  hours. Each fetch checks again that the profile
  may see the work and the copy's library, and download; one that may not gets `not_found`
  ([playback.md](playback.md#converted-downloads)).

At `GET /devices/{id}/downloads`, a `wait` entry in `downloads` or
`others` may include `prefix`. Older clients still wait for `collect`.
The prefix has the shape of `file`. Its `bytes` is the length covered by
`chunks`, one SHA-256 per full `chunk_bytes` bytes, with no subtitles.
Its URL takes ranges relative to byte zero and stops at this length even
after the file grows. The key covers that download, attempt and length.
A replaced attempt gives 404 or interrupts a response already started.

Only `collect` supplies `file`, including its final size, any last short
chunk and subtitles. Both objects identify the conversion as `attempt`
(a UUID). Discard partial data from another attempt. After checking the
whole file, include `attempt` with `state: on_device` in
`PUT /devices/{id}/downloads/{download}`. A different attempt at the
transition returns 409. Older clients may omit the field.

**Pictures** aren't keyed: a work's, a person's, a profile's, a box set's
or a collection's picture, or a channel's logo, is fetched with the
session's cookie, like any other route, and an `<img>` sends it by
itself.

- A profile's picture and a channel's logo are cached for a day
  (`private, max-age=86400`), whatever is asked, at their own size; a
  changed profile picture has a new address (`?v=`). The rest are served
  by hash, as below.
- A picture asked for with its hash (`?v=`, as listings give it) is
  cached for a long time (`Cache-Control: private, max-age=31536000,
  immutable`); a changed picture has a new hash and so a new address. One
  asked for without its hash, or with an old one, is checked each time
  by its `ETag` (`private, no-cache`).
- Pictures are served only as JPEG, PNG, WebP or GIF, resized by the
  server to the width asked for (`?width=`), from a fixed set of widths
  ([jellyfin.md](jellyfin.md#pictures)); each width at an address with the
  picture's hash is cached as long. The web client offers the browser a
  card's picture at 240 and 480 pixels and as it is (`srcset`, with its
  laid-out size in `sizes`), and a backdrop across the page at 720, 1080,
  1280 and 1920, so it fetches what the card's size and the screen's
  density need. A poster's and a still's card widths are made as they're
  fetched ([catalog.md](catalog.md#artwork)).

## Events

One stream per signed-in client, by server-sent events:

```
GET /api/v1/events?after=<seq>
```

```
id: 81244
event: work_changed
data: {"seq":81244,"work":"0193b2d4-…","fields":["watched","progress"]}

id: 81245
event: live_taken_back
data: {"seq":81245,"session":"…","channel":"…","message":"…"}
```

- Each event has the stream's own number as its `id` (and in its data, as
  `seq`), so a reconnecting client sends `Last-Event-ID` (or `after`) and
  gets what it missed. An event about a change carries the catalog's
  number for it too ([catalog.md](catalog.md#changes)).
- The numbers start at each start from the time (milliseconds × 1024), so
  they rise across restarts, and stay below 2^53, JavaScript's largest
  exact integer, until 2248.
- If it missed too much (beyond what the server keeps: an hour, or the
  last 65,536 events in a burst), or gives a number from before a restart
  or one the server hasn't reached, the first event is `reset`: the client
  reloads what it shows, then carries on from the `reset`'s `id`.
- When the server stops, every stream gets `server_stopping`, then ends.
- The web client holds one stream a page, and lets it go while the page
  is hidden and as the page is left for another address (`pagehide`):
  browsers allow six connections to a server over HTTP/1.1, and a page
  kept for Back (Chrome and Edge keep one for about a minute) would keep
  its stream. Shown again (`pageshow`), the page opens it again with
  `after`; one that had seen no event opens it afresh and asks again for
  what it shows ([web.md](web.md#shape)).
- Administrators with administration confirmed get Activity's events
  ([web.md](web.md#activity)): `activity_session` as a session starts,
  changes (a pause, a seek, a new decision, its device renamed or
  removed) or ends, only for the sessions
  they may see; `activity_downloads` with the `downloads` that changed in
  the download queue, only for the profiles they may see there (with
  `progress` where only how far they've come changed); and
  `activity_server` every 10 seconds with the server's
  numbers. When confirmation lapses, they stop.
- A file's seek previews made while a session plays it give that
  session's client `previews_ready` with its `session` and `previews`
  ([playback.md](playback.md#progress-and-markers)).
- When a profile's converted downloads change (asked for, converted,
  ready, collected, ended), that profile's clients get
  `conversion_changed` with the `downloads` that changed, and so do the
  clients of the account's profiles that manage its downloads, who list
  them too
  ([playback.md](playback.md#converted-downloads)); with `progress`, only
  how far they've come changed (each percent converted, or fetched by
  their device), which a device doesn't check in for.
  However many changes come at once, each is told.
- When a library is added, changed or removed, those who see it get
  `library_changed` with its `library`, and `files` (true) when an
  administrator added or removed a folder of its, forgot files or removed
  the library, or a recording added its folder. Adding, removing or moving
  works in a collection also sends `library_changed` when the membership
  or order changes. The server looks up the library before the write so a
  failed read afterward can't lose the event. When works change, as a
  scan finds or loses them, a recording is added or deleted, matching finds them, an administrator matches
  one or marks it as the owner's own, they're refreshed in their library's
  language ([scanning.md](scanning.md#refreshing)) or their pictures are
  fetched, as a move brings edits, labels, pictures or dates added,
  as a run of probes has read files (their length, picture and tracks),
  when an administrator changes a title's labels, details or artwork, or when files are
  forgotten or removed with their folder or library (naming, as a scan
  does, the other libraries with those titles too, which may be
  unavailable there now),
  one `works_changed` names every library they're in,
  `libraries`: matches and refreshes that come within a second of the
  first are told together, and a picture run tells of what it fetched every few seconds
  as it goes, labels, details and artwork edited are told at once and then,
  while more are, every 10 seconds at most, so pages showing works ask again once for each, however
  many libraries it touched. Each profile is told only of the libraries
  it sees, and gets the event only if it sees one of them, unless works
  in no library changed too (a film credited to someone, a box set's
  part): then everyone gets it, with `libraries` empty for one that sees
  none of them. Without `libraries` (a collection's rules changed), works
  in any library may have changed. Pages showing the works refresh:
  their titles, pictures and credits, and what's waiting for a match
  ([scanning.md](scanning.md#progress)). An event naming one library,
  and about no works in none, also has it as `library`, as before
  `libraries`. `library_changed`,
  `scan_started`, `scan_finished` and `scan_queued` go to those who see
  the library, and `works_changed` as said above
  ([accounts.md](accounts.md#limits)); limits are read again as events
  come, so a change to them applies at once.
- When a box set changes (read from TMDB, its poster chosen or fetched,
  hidden or shown), everyone gets `box_set_changed` with its `box_set`; pages
  showing it ask for it again, and a profile that doesn't see it ignores
  it ([Box sets](#box-sets)).
- When a scan of a library's location starts, everyone who sees it gets
  `scan_started` with its `library` and `scan`, the scan's own number
  (the `seq` of its `scan_started`), and `scan_finished` with the same when
  it ends, however it ended; what it found is in the library by then
  ([scanning.md](scanning.md#progress)). A `works_changed` follows, naming
  its library and any other that holds some of the same titles, unless the
  scan is sure it changed nothing: titles are read again for that, and
  only the scan's status and the library's folders for `scan_finished`.
  Administrators also get its
  `location`; others don't, as locations are shown only to
  administrators, and a client pairs a start with its end by `scan`. A
  stream that starts afresh (no `after`), or after `reset`, begins with a
  `scan_started` for each scan running then, numbered as the stream's
  last event but with its own `scan`, so a client knows what's being
  scanned without asking. When a scan of a location joins the queue or
  leaves it (queued, run now, hurried, canceled, or ended), or becomes
  due as a wait runs out (a retry's, or one its scan asked for, which
  writes nothing to the queue), those who see the library get
  `scan_queued` with its `library` and `queued`, whether a scan of it
  waits or runs then (null when the queue can't be read: unknown, not
  "not queued"; a scan whose wait ran out then is asked about again
  for about a minute, and told once it's found due), and administrators
  its `location`; a client reads the library's scan
  again then, so no client asks on a timer to see whether one is still
  queued. A
  client asks again while a library is scanned, and stops at its end:
  never by guessing how long a scan takes. The counts aren't on the
  stream: while a scan runs, a client asks `GET /libraries/{id}/scan`
  every few seconds.
- When a profile's own data on a work changes (marked watched or
  unwatched, taken off Continue Watching, or its place moved by a play,
  from any client or a Jellyfin app), that profile alone gets
  `work_changed`, with the `work`, which `fields` changed (`watched`,
  `progress`, `hidden`, `my_list`, `following`, `rating`) and `profile_seq`, the profile's number for the
  change ([catalog.md](catalog.md#changes)). A play moving on sends one
  with `progress` alone each time its place moves; a client asks again
  for that at most every half minute, the last one after the wait.
  A client asks for Home again on `work_changed`.
- When a collection on Home or on a library's home changes (works added,
  taken out or moved, its title or rule, or it's deleted) or a library's
  rows are arranged, from any client, a tool or a move from Plex, those
  who see the library get `home_changed`, with the `library`; when Home's
  rows are arranged, or changes were too many to tell one by one,
  everyone gets it, without one. At most one is sent every 10 seconds for each library, and for
  Home's rows: changes meanwhile are told by one more once that's passed
  ([catalog.md](catalog.md#rows-and-changes)). Clients ask for Home, and
  that library's home, again.
- When a profile changes its theme, font set or text size, or its
  picture is set or removed, that profile alone gets `profile_changed`,
  with the `profile` and what changed: its whole `appearance`, or its
  `picture`'s address (null without one), so its other open browsers
  redraw at once ([accounts.md](accounts.md#appearance)). When what a
  profile's limits let it see changes (its own limits, or its main
  profile's, which cap them), each profile touched gets `profile_changed`
  with `"limits": true`: its clients ask `/me` again, and drop what they
  showed under the limits before ([web.md](web.md#kept-screens)). When a
  profile's language or `interface_language` changes, or the server's
  language for a profile that follows it (no language of its own), it
  gets `profile_changed` with `"languages": true`: its clients ask `/me`
  again and are shown in what it says ([web.md](web.md#languages)), and
  its remotes' sockets ([remote.md](remote.md)) word what they send
  again.
- When a want changes (made, joined, its state or progress read from
  Radarr or Sonarr, or removed), the profiles that asked for it and see
  its work and library, and administrators, get `want_changed`, with the
  `want`, its `work`, `library` and `state` (`removed` once it's gone for
  that profile). A request that goes by itself sends one `removed`, with
  no `want` and its movie or show as the `work`. A client reads its
  requests or the wanted list again ([automation.md](automation.md#the-api)).
- When a connection's health changes, administrators get
  `connection_health`, with the connection's id and its health, or `null`
  when it's gone ([integrations.md](integrations.md#health)).
- When a backup reaches a stage, is made or fails, a restore reaches a
  stage, or backups' settings change, administrators get
  `backups_changed`, with the `stage` (`copying`, `checking`), the `file`
  made or why it failed (`reason` and `reason_values`, as the list's
  failures have them, and `error`), the restore's stage as `restore` (`checking`,
  `unlocking`, `copying`, `backing_up`, `ready`, or `failed` when it
  stopped part-way) with `keys` once it's known whether the restore puts
  the backup's keys in place, or none of them for settings
  ([ops.md](ops.md#backups)). The list (`GET /server/backups`) says the
  same as `running`, `restoring` and `restoring_keys`, what sets the folder
  outside Settings as `folder_set_by`, with why it can't be used as
  `folder_problem`, and `watching`, how many people are
  watching now, for the restore's warning: a count, never who.
- A profile sees only events about what it may see: its own data, its
  libraries, its sessions; administrators also server events.
- Event types are `EventType` in the [OpenAPI document](../crates/api/openapi.json),
  a list that grows; a client ignores types it doesn't know.
- A comment line every 30 seconds keeps proxies from closing the stream. It
  ends at once with its sign-in.

The profile's [notification event](notifications.md#the-api) asks it to
refresh history and unread counts after arrivals or changes to read state.

## Web push messages

What the server pushes to a browser's subscription
([notifications.md](notifications.md#downloads-by-web-push)): JSON,
encrypted for that browser alone, read by the web client's service worker
in its `push` event. Stories carry `kind`, `title`, `body`, `link` (a client
path), `profile` and `tag`. New episodes name their show and how many
there are, as the bell does. Held stories sent together open history.
Download reminders also say what the device has waiting:

```json
{
  "kind": "download_ready",
  "reason": "ready",
  "title": "Bosh",
  "body": "3 downloads are ready for iPhone. Open Bosh to download them.",
  "link": "/downloads",
  "tag": "downloads-0193…-0193…",
  "device": "0193…",
  "profile": "0193…",
  "count": 3,
  "bytes": 3400000000,
  "why": null
}
```

- `kind`: `download_ready`, the first word of downloads ready or failed;
  `download_nudge`, a reminder of ones still waiting or stalled.
- `reason`: `ready`, `failed` (`why` is `conversion` or `copy_gone` when
  they all failed for one reason, else null) or `stalled`.
- `title` and `body`: the words to show, in the profile's language,
  naming the device and never a title.
- `link`: where tapping it opens the web client: Downloads. The service
  worker takes only a path of the client's (never another site, never
  `/api/`); anything else opens Downloads.
- `tag`: the same for each device and profile, so a newer notification
  replaces the one before it, never another profile's on the same
  browser.
- `device`: the device it's for (the browser's own id); `profile`: the
  profile whose downloads they are. The service worker shows the
  notification whatever they say, and does nothing more; the page a tap
  opens checks in (`GET /devices/{id}/downloads`) as its own session.
- `count` and `bytes`: the ready downloads for the device, and their
  files' sizes together; not used by the web client yet, which starts
  Background Fetch from its check-in, not from the push
  ([notifications.md](notifications.md#downloads-by-web-push)).
- **Never**, in a reminder, a title, a key, a keyed address or anything
  else that opens a file: the page checks in for those, with the browser's session.

## Remote control

Controlling another device's player needs both directions at once, so it
uses a WebSocket, `GET /api/v1/remote` (upgraded), with the same sign-in:

- A player announces itself (its device, what it can be told to do) and
  reports its state; a remote lists the account's players and sends
  commands (play this, pause, seek, next, previous, tracks, stop,
  volume).
- Only players of the same account are listed and reachable; another
  account's never. [Group playback](playback.md#synchronized-playback)
  keeps this rule. The server checks permission for each AirPlay target
  under [Who may cast](casting.md#who-may-cast), even in a saved group.
- Jellyfin apps' sessions appear here as players, and the web client
  controls them through this
  ([jellyfin.md](jellyfin.md#sessions-and-remote-control)).
- Messages are JSON, typed, and listed in the OpenAPI document's
  extension for the socket (`x-websockets`, by path: the client's messages,
  `RemoteIn`; the server's, `RemoteOut`; and the close codes).

Built so far (the `targets` crate and `crates/api/src/remote.rs`):

- **Targets**: one model for everything a remote plays on. A target has an
  id, a name, a kind (`player`; `google_cast` and `airplay` with casting;
  `jellyfin_app`, a Jellyfin app, named for its device (by the name the
  person gave it, if they gave one), with its `app`
  name and version beside; a list that grows), what it `can` be told
  (`play`, `pause`, `seek`, `next`, `previous`, `tracks`, `stop`,
  `volume`: what the profile it's
  listed to may tell it, so a cast device offers neither `seek` nor
  `volume` to a profile that may not see what plays), and its state (`playing`:
  idle, starting, playing, paused or buffering; the work and its title,
  `position_ms`, `duration_ms`, `volume`, the audio and subtitles and the
  tracks to choose from). Every target takes the same commands: `play` (a
  work, from `start_ms` or the place, with the copy and tracks chosen, and
  what follows it, `from` a list or as titles, `then`),
  `pause`, `resume`, `seek`, `next`, `previous`, `tracks`, `stop`,
  `volume`.
- **The interface** (`targets::Target`): a target describes itself, gives
  its state, says whether someone reaches it (`reach`: yes, listed but
  refused, or never), and carries out a command. It registers with
  `targets::Targets` and is listed until its registration is dropped; it
  calls `Targets::changed` when its state moves. `Targets` checks the
  reach and what it can do before a command is sent, so another account's
  target is never listed or reached, whatever it is. Each cast device
  listed implements the same interface (its reach is the household's,
  and what it plays is shown only to a profile that may see the work:
  `state_for`, [casting.md](casting.md#who-may-cast)); its `problem` says
  why a cast it took didn't play, and a command refused for a PIN answers
  `pairing_needed` ([casting.md](casting.md#airplay-pairing)). A device's
  other refusals have the code they'd have over HTTP: `not_found` for a
  title the profile may not see, `too_many_requests` with `retry_after_s`
  (as `Retry-After`), `internal` when what the server keeps can't be read,
  `cast_failed` when the device didn't play it, `conflict` when nothing
  plays to control, `forbidden` for moving what the profile may not see. A
  Jellyfin app joins as a player of its sign-in's profile while its
  `/socket` is open
  ([jellyfin.md](jellyfin.md#sessions-and-remote-control)). [Synchronized sessions](#synchronized-sessions) use this socket too.
- **The socket**: on connecting, a client is sent `targets`, every target
  its profile sees, then `target` and `target_gone` as they change. It may
  send `hello` (its device, its tab, its browser and system as codes, and
  what it can be told; a `name` only where it was given one) to be listed
  as a player until it disconnects, then `state` whenever its state
  changes; it's sent `announced` with its id, and `command`s for it, each
  with an `id` it answers with `answer` (`ok`, and when not a `reason`
  code: `nothing_plays`, `cant_now` or `too_late`; or a `message` in its
  own words where it has no code). A player's name and reasons are worded
  by the server in each reader's language (a name from codes comes with
  them, so a client may word it itself); one with no browser it knows is
  "A browser". A tab's own id is made from its account, device and tab, so it's the
  same each time the tab connects. A socket of the same tab
  still announced is pinged: one that answers within 2 seconds is a live
  tab's, so the newcomer is a duplicated tab's copy and is closed (4409)
  to connect again with a tab id of its own; one that doesn't is one the
  tab left, and is replaced (closed with 4409). Without a tab, the
  device's id while it's free. A player that doesn't answer within 5
  seconds is reported as not answering, and a command of its still queued
  on the server then isn't sent: its sender is told at once that it
  wasn't carried out (`unavailable`). A player that goes, or switches profile, after a command was
  passed on to it may have carried it out: what a Jellyfin app's Play
  queued for it stays, as for one that doesn't answer. The remote is told
  which: that it went away (`gone`), or that it's on another profile
  (`other_profile`). A command sent says how long the player
  may still carry it out (`within_ms`, the 5 seconds less one for the
  answer's way back) and the socket's clock (`at_ms`): a player takes how
  much later than its quickest message of the last 2 minutes a command
  came as how late it is (a player is sent `clock`, the socket's clock, at
  each 30-second check, so it always has one),
  and answers `too_late` rather than carry out one its sender stopped
  waiting for. A
  remote sends `command` with its own `id` and a target, answered `done`
  once the player answered, or `error` (the API's codes; a refusal
  carries the command's `id` when it could be read, and a `cast_failed`
  its caster stopped the `reason` `stopped`, which isn't told as a
  failure). An account has at
  most 32 players open; a client may send 20 messages a second (bursts of
  40), up to 64 KiB each. A refused command is answered by its `id`;
  other refusals only the first of a run. A client is closed (1008) at
  100 refusals, five a second forgiven with time. The 32 count each tab.
- **A browser's tabs** are one player: every tab of a browser (a device
  id) is listed as one target, by an id made from its account and device
  (`announced` gives it), so it's the same whichever tab connects. Its
  state is its tab's that plays, else the one focused or shown last's;
  a command for it goes to that tab. A tab says when it's focused or shown
  (`focus`; on connecting, only while its window is focused). Its
  `hello` records the browser among the account's devices if it isn't
  yet ([playback.md](playback.md#an-accounts-devices)); the browser's
  `used_at` is when its record says it was last used, moved by focus and
  play (kept at most once a minute). A browser's name is the one its
  record holds (`PATCH /api/v1/devices/{id}` with `{name}`, by any profile
  for the browser it's using; `GET /api/v1/devices/{id}` reads it),
  listed at once wherever it's open; else its browser and system
  (`unnamed` then). A tab's own id is never listed or reached.
- **Switching profile**: when the socket's session switches profile (seen
  at the next check, or at once when the client sends `check`), the
  socket switches in place: it's sent `profile` with the new profile,
  then `targets` as that profile sees them, and its player stays listed
  under the same id as the new profile's, its state idle until it
  reports again and its commands waiting dropped.
- **Another profile's player**: a command reaches a player on the
  sender's own profile only (a browser's tab on it, where it has one). Another profile's player of the same account
  is listed (`reachable: false`, its name only: its state is shown idle)
  and its commands answer `other_profile` (403), until switching a
  player to the sender's profile ([casting.md](casting.md#who-may-cast))
  is built.
- **The queue** ([playback.md](playback.md#the-queue)): a
  target's state carries `queue`, with the `session` that plays, the
  queue's `version`, how many are in Up next and the first of them; a
  change to the queue sends the state again, and clients fetch the whole
  queue from the session's routes when the `version` moves.
- **Progress** is never the socket's: a player told to play asks to play
  with its own session, whose reports keep the place
  ([playback.md](playback.md#sessions)).
- **Sign-in**: the web client's session, from this server's own pages
  only (a browser's `Origin` must match the address it asked: `Host`, or
  behind a named proxy the host it forwards, `X-Forwarded-Host`'s first or
  `Forwarded`'s); the
  socket checks the sign-in every 30 seconds and at once when sign-ins may
  have ended (without counting as the session being used), and before each `hello` and `command` (which do
  count, as a request does), and closes
  with code 4401 when it ends, and 1001 when the server stops. The
  forwarded headers are believed only from proxies the owner named
  ([remote.md](remote.md#named-proxies)).
  A sign-in that can't be checked for the moment (the database busy)
  keeps the socket, for 5 minutes at most: unchecked that long, it
  closes with 4401 as if it had ended. Each check also pings, and a client
  silent for three checks is closed (4408), so a vanished player leaves
  the list. The same code asks an attaching browser to reconnect
  when a temporary error prevents a fresh access check.
- **A client that stops reading** is let go: a message it doesn't take in
  within 10 seconds ends its socket, and its player leaves the list. One
  that reads slowly has that long for each.
- **Closing**: a socket the server closes sends its close (within the same
  10 seconds), then reads on, dropping what comes, until the client's close
  answers it (a second at most): let go with the client's messages
  unread, the connection would be reset, and the client could lose the
  last messages and the close's code. A close the client sends is
  answered, within that second, so its browser knows it closed cleanly;
  its player leaves the list at once.

### Saved device groups

`GET /api/v1/playback/groups` returns the signed-in account's `groups`
by name, whether this profile `can_edit` them and the `devices` it can
add now. Each group has an `id`, `name`, `version`, visible `members` and
a count of `hidden` members. Count both toward the limit. Devices and
visible members give the stable remote target `id`, `name`, `apple_tv`
and `available`. A reachable player that accepts timed plans also gives
`synchronized: true`. A browser's tabs have one target id. No playback state
comes with a group.

- `POST /api/v1/playback/groups` takes `name` and `members`, an array of
  2 to 10 distinct target ids from `devices`. It returns the group (201).
- `PATCH /api/v1/playback/groups/{id}` takes `version` and any of `name`,
  `add` and `remove`. Both arrays take target ids. An addition must be
  available. A removal must be a visible member, even if offline.
  The rest stay. The answer is the changed group with a new version.
- `DELETE /api/v1/playback/groups/{id}?version=…` removes the group (204).
- Changes require a profile without viewing limits (403). Another
  account's group answers 404. A stale version answers 409. An invalid
  or taken name, an invalid selection or trying to save a 501st group
  answers 422 and changes nothing.

See [saved device groups](playback.md#saved-device-groups) for names,
access and availability. None of these requests starts playback.

### Synchronized sessions

A session lasts in memory. All routes here require a web sign-in. The
[remote socket](#remote-control) carries a separate plan for each
participating tab. See [playing devices](playback.md#playing-devices)
for the timing and access rules. The [SyncPlay adapter](syncplay.md#jellyfin-requests-and-events)
shares the coordinator through the server. Jellyfin app tokens do
not grant access to these web routes.

For a live channel, send `channel` in place of `work`, without `start_ms`
or `from`. The membership and version checks below still apply. Only a
browser announcing `synchronized`, `live_sync` and all four capabilities
`play`, `pause`, `seek`, `stop` can receive a live plan. Include
`screen_height` in pixels when known. The server uses the socket's
network and sign-in. It checks Live TV access on this profile and the
household's eligible Apple TVs. A browser sharing a tuner id with a
selected TV gets 409. No common stream answers 503. Exceeding
the profile stream limit on start or join answers 429.

For a channel, the session list uses the channel id in `work`, with
`live` carrying the name, number and seek bounds `start_ms` to `edge_ms`.
The private plan instead omits the catalog work and carries
`live.channel`, `playback`, `stream`, `first`, `origin_ms` and `edge_ms`.
Load `g{first}-{ticket}.m3u8` relative to that private stream directory.
Report the viewer id as `playback` and use [media time](live.md#watching-together)
throughout. A failed or ended receiver gets an `unavailable` plan.
Losing the shared stream sends that plan to all remaining browsers.
Alongside pause, resume, seek, join, leave and stop, use
`next`, `previous`, `channel` with a channel id, or `live` to return
to the shared live point.

1. Announce `hello` with `play` in `can` and `synchronized: true` only if
   the player can schedule playback, change rate and seek. Sample
   `GET /api/v1/time` several times. Map its `at_ms` to the midpoint
   of the shortest round trip on the player's monotonic clock. Repeat
   periodically and after waking. Socket `clock` messages have a different origin.
2. `POST /api/v1/playback/synchronized-sessions` with `work`, optional `start_ms` and
   `from` as for Play, and `members` in order. Give 2 to 10 distinct
   remote target ids. For a saved selection, include `group` and its
   `version` and send the exact confirmed members, even a single one.
   A stale version answers 409. A target that can't join answers 422
   with `details.target` before anyone starts. A title outside the
   profile's access answers 404. Offline copies answer 503. A 201 means
   the session was created. Each device still has to load its own stream.
3. The selected tab gets `{"type":"sync","plan":…}`. Treat each plan as
   the complete current instruction. A new `ticket` means a new play
   unless [attaching to a running browser](#attaching-to-a-running-browser).
   Ask `POST /api/v1/play` for its `work` with the announced device,
   that device's profile and choices, and the ticket as `sync_ticket`.
   Keep the ticket private. Use it again with `replaces` for a retry,
   quality step or track change. The server supplies the start position.
   If the first response was lost, retry that ticket without `replaces`
   before playback starts. A 410 means the reservation ended during
   startup. Prepare the new stream paused and keep a previous play until
   the replacement plays. Stop only the stream the plan names. If a
   handoff fails, a previous plan can return with its original ticket.
   A failed play never falls back to a separate play.
   Compatible players can [share a video conversion](playback.md#shared-video-conversions).
   Use only the stream key and session id returned for this player.
   They end independently, even when the server counts one conversion.
4. For each new `revision`, cancel the previous schedule. On `prepare`
   or `pause`, hold at `position_ms`. On `play`, start there at server
   time `at_ms`, accounting for receiver delay. If late, advance by
   the elapsed time. A change to `rate_per_mille` (1000 is normal) or
   `status` alone keeps the schedule. On `stop`, `unavailable`, profile
   change or disconnection, stop locally and discard the ticket,
   except for a [brief interruption on an attached browser](#attaching-to-a-running-browser).
   `unavailable` gives no details of the next title.
5. Send `{"type":"sync","reading":…}` on the same socket. Echo `session`,
   `ticket` and `revision`. Give the media session as `playback`, the
   measured `position_ms`, the sample time in server milliseconds as
   `at_ms`, actual `rate_per_mille` and `state`. Report `ready` once
   buffered, with estimated startup `delay_ms`, then `playing` while
   playing, `buffering` on a stall, `ended` at the end or `failed` if
   playback failed (omit `playback` if none started). Keep reporting
   about once a second, including while paused or waiting. A browser
   can send extra readings just after release and every 200 ms while
   correcting. While measuring motion after release or a return to
   normal speed, omit `rate_per_mille`. This confirms playback without
   establishing alignment or starting a speed change.
   On `playing`, optional `delay_ms` from 0 to 100 estimates
   the total time lost switching speed and returning to normal. Larger
   values are ignored. This affects which player to adjust, never
   readiness or the measured position. An idle
   player joining a paused session confirms membership with `ready`.
   A player replacing a previous play still needs a playing sample
   to commit the handoff. Old plans,
   duplicate or older timestamps and samples over two seconds old are
   ignored. A sample up to 100 ms ahead counts as arriving now. A larger
   lead is ignored. Keep sending ordinary playback reports
   for Automatic. Only the shared clock supplies progress.

`GET /api/v1/playback/synchronized-sessions` lists the account's sessions whose
current work the caller can see. Each gives its `id`, `work`, position,
mode, anchor time, members and their status. Both the 201 response and
this list include the following fields.

- `saved_group` gives the saved selection's `id` and `name` at start,
  even for a confirmed subset. Renaming, editing or deleting the group
  leaves this snapshot alone. A one-time selection gives `null`.
  Receiver plans never include the snapshot.
- Each visible member has a boolean `confirmed`. It starts false and
  becomes true when that player's current stream commits with a
  `playing` sample. An idle device joining a paused session can confirm
  with `ready`. A device replacing an earlier play still needs to play.
  A peer's sample never counts. Changing streams resets confirmation,
  even with the same ticket. Pausing keeps a playing confirmation.
  A paused join loses its `ready` confirmation on buffering or a new
  plan revision. It can confirm again with `ready` while paused or
  `playing` after resume. A TV still showing another cast is unconfirmed.

The first player's profile gets `queue_version` once the queue is
available and uses the session id on the usual
`/api/v1/playback/{session}/queue` routes. Other profiles receive no
queue titles. Adding a title checks every participating profile.
A live queue moves once its device starts. When the whole selection
moves together, wait for the last handoff. A partial move leaves the
queue with the players that stayed. A failed attempt can restore a
previous play, even after another selection canceled an intervening
attempt. See [changing the selection](playback.md#playing-devices) for
which group keeps the queue when players split. If the stream limit allows only
one group, a complete replacement gives up the old stream at startup.
The server consumes one entry on Next or on an end report with autoplay.
It stops at the end if autoplay doesn't apply or the next title can't
start. An explicit Next with an offline title answers 503.

`POST /api/v1/playback/synchronized-sessions/{id}` takes an `action` of `pause`,
`resume`, `seek` (with `position_ms`), `next`, `join` or `leave`
(with `target`), or `stop`. Success answers 204. A competing change
or nothing to skip to answers 409. A player on another profile joins
from its own profile. Another account's session answers 404. A profile
that can't see the work can only pause, resume or stop by id.

A session holds at most ten devices, including any joining for a swap.
For a swap, send `leave` with `target` and an optional `if_confirmed`
target id. The server checks both members together before removing
`target`. They must still be distinct and visible in this session,
and the member staying must still be confirmed on its current stream.
If a check fails or removing a required player would cancel a
[remote start](jellyfin.md#saved-group-players), the server answers 409
and leaves the selection alone. Omit `if_confirmed` for an ordinary leave.

Remote pause, resume, seek, next and stop for a participating player
control the group. Previous returns the group to the start of the
current title. Volume and track choices stay local.

#### Attaching to a running browser

In the [join flow](playback.md#joining-without-interrupting-playback),
a browser must explicitly advertise that it can attach a plan to a
playing stream. Today's `synchronized` flag alone promises only that
the player can start from a ticket. Older browsers can still play
in groups. Their ordinary plays stay out of the list of joinable plays.

The browser sends its per-page `tab` on the play request and advertises
`attachment: true` alongside `synchronized` in the remote socket's
`hello`. The server sends `sample` with an opaque request id, playback
and copy. The browser echoes those fields with the measured position
and time on the server clock, both in milliseconds. It answers only
while the element advances at normal speed. Otherwise it echoes
the request without a position or time to decline the sample.
The first plan's
`attached` names the existing playback. If that no longer matches,
the tab sends `decline` with the session, ticket and playback.

Ask the exact playing socket for a timed reading of the current
playback. Bind the reply to that request, tab, stream and current
playback state. Reject stale readings and replies from another tab.
On success, the first plan explicitly identifies the playback already
bound to its ticket. The matching player keeps its stream and starts
sending synchronized readings. This is the sole exception to opening
a new play for a new ticket. A mismatch cancels the attachment
without opening a stream or stopping a newer play. Never accept the
joining player's position as the source reading.

When the original player returns to ordinary playback, send the
matching tab a release for the current ticket and stream. Include
the [settled state](playback.md#joining-without-interrupting-playback),
position, anchor time and normal speed. Cancel schedules, restore
normal speed and retire the ticket without pausing the element on
detach. Apply the released state and position only to finish an
outstanding group hold or seek. A newer ordinary playback action
always wins. Ignore a late release for a previous attachment.

The last plan has `release: true`. After a socket interruption the
same page sends `reconnect` with its ticket, playback and work. The
server replies with the latest plan, the matching release, or
`detached` for a reservation that cannot be recovered.

On transport loss alone, let the original browser keep playing or
stay paused. Cancel local schedules and temporary rates. With other
confirmed players, reserve its place for up to ten seconds without
holding the group. Invalidate the old connection immediately. Require
the same sign-in, profile, tab, attachment ticket, stream and current
access before sending a plan or release on reconnect. An unrelated
connection cannot claim or cancel the reservation. At expiry remove
the disconnected member and stop its joined stream. When the same
ticket reconnects, apply a local pause or seek made by the viewer
during the interruption to the group. A local buffer recovery never
moves the other players. If the server
already restored ordinary playback, deliver the matching release
instead of a plan and leave the ordinary stream open. Keep the
ordinary stream controls available to the original player. Sign-out,
revocation, profile change and explicit stop always take effect at once.

#### Joining from a browser

**Later web API work.** A browser that wants to join uses its web
sign-in and the [same coordinator](playback.md#joining-a-running-play)
as other clients. The initial SyncPlay release needs browser support
for attaching to a playing stream above. It does not add web routes
for discovering or joining ordinary plays.

- Ask for the [plays this player can join](playback.md#finding-playback).
  The existing synchronized session list omits ordinary plays and
  serves a different purpose. The browser must be able to discover
  both kinds with one request.
- Submit the chosen offer's opaque id for this tab. Resolve the
  account, profile and receiving player from the authenticated
  connection. Recheck eligibility and return a fresh list on a
  stale selection. Never infer a match from a device name or title.
- Deliver the plan to that tab on its existing remote socket. The
  joining browser opens its own ticketed stream. Use the usual
  synchronized readings, controls and leave action from then on.
  No Jellyfin token, group id or socket is involved.

## Languages

- The language for `message`s, `details.fields`, row titles, sort and
  filter names, this computer's connection and anything else the server
  writes is chosen once per request, of the languages the server has
  (American English only until version 1): for a request with a session
  cookie, its profile's own language (the server's where it chose none),
  else the one it chose to be shown in where Bosh isn't in its own
  (`interface_language`); else the first of the `Accept-Language`
  header's the server has, by weight; else the server's language
  (Settings → Server's, the one metadata is fetched in), else English. A
  language matches by its base (`en-GB` is `en`). The Jellyfin-compatible
  API, and a request with an app's or tool's token, choose alike, without
  a profile. A push is written in its profile's, as a request of its
  would be without `Accept-Language`.
- The server's words are in its catalogs, `crates/i18n/locales/<language>.json`,
  in i18next's format (nested keys, `{{name}}` for what goes in,
  `{{name, possessive}}` for whose something is, by the client's rule
  ([web.md](web.md#languages)), `_one`/`_other` for counts), built into
  the binary; a word a language lacks is English's. What clients decide
  by is never translated: `code`, `details.why` (`offline`,
  `transcoder_down`…), enum values.
- **Reasons are codes the client words.** Why something didn't work, and
  what it found, is sent as a stable code with what goes in its words,
  never as words: a connection's reason and an open's facts (`reason`
  and `reason_values`: `tmdb.key_refused`, `rate_limited` with
  `seconds`; [integrations.md](integrations.md#health)), why a file
  couldn't be probed (`cause`: [scanning.md](scanning.md#errors)), why a
  backup failed (`failures[].reason` and `reason_values`, the
  `backups_changed` event's alike) and why a backup can't be read
  (`backups[].problem_reason` and `problem_values`: [ops.md](ops.md#backups)). They're
  stored as codes too, so each person reads them in their own language
  whenever they're shown, and a client that doesn't know a code yet falls back to the
  words beside it (an error's `message`, a failure's `error`, which keeps
  what happened in English for logs and tools). What an outside program
  or the system said is a value put in as it said it, never translated:
  FFprobe's reason for a file it rejected (`reason`), what the system
  said when a backup failed (`said`), a player's own reason for refusing
  a command. The words the server writes itself (messages, fields' whys,
  row titles, an integration's settings' titles and descriptions, served
  in `settings_schema`) are written in the request's language. The
  remote control socket's refusals and targets' words are in the language
  chosen as it opened, chosen again as its profile switches or profiles'
  languages change (`profile_changed` with `"languages": true`, the
  server's among them); its close reasons are diagnostics, in English, and clients go
  by the close code. While a server waits for a backup's keys it has no
  database open, so its answers go by `Accept-Language` alone. Each key
  the code uses is in the English catalog, and each key in it is used: a
  test fails otherwise, and when an error or a settings schema is made
  from words rather than a key.
- The server's language is read once and kept until Settings → Server
  changes it, in one cache the API makes and gives the
  Jellyfin-compatible API (`Api::server_language`), so both forget it at
  once.
- Metadata comes in the language the catalog has for the profile
  ([catalog.md](catalog.md#languages)).
- A work's text says which language it is in (`language`, a [Language](#types)), as it can be the library's while the person's is
  still to be fetched; `original_title` carries the work's original
  language too. Clients mark the text with it, so each script gets its
  faces and direction ([web.md](web.md#languages)).
- Numbers and dates in answers are values, never formatted text; clients
  format them in the language shown.

## Caching

- Answers carry `Cache-Control: no-store` unless a route says otherwise.
- Things that change rarely (a work, a library's browse description)
  carry an `ETag`; `If-None-Match` answers `304`. Changes that must not
  overwrite someone else's (editing metadata, settings) take `If-Match` and
  answer `412` when it no longer matches.
- JSON answers of 1 KiB or more from the routes browsing reads (Home,
  libraries, works, shows, people, search, My List, collections,
  playlists, box sets, rows, Live TV's guide, channels, start and
  groups, and the OpenAPI document; each route matched whole) are gzipped (a fast level) when the request accepts
  it, with `Vary: Accept-Encoding`. Only answers whole when they're made:
  media, pictures, downloads, the event stream, logs followed and any
  other stream never are. Those over 128 KiB are compressed on background
  threads, two at once at most, never behind a scan's pictures. One that
  waits a second for its turn is sent as it is, and one whose client
  disconnects first isn't compressed at all. The OpenAPI document never
  changes while the server runs, so it's compressed once and kept.
  Answers that carry secrets (keys, tokens,
  codes, sessions, stream addresses: sign-in, the account, backups,
  connections, the move from Plex, a work's seek previews) aren't either,
  so the sizes of compressed answers can't be used to guess them beside
  something a request reflects (BREACH). A route is compressed only once
  it's listed. The web client's files come compressed from its build
  ([ops.md](ops.md#the-web-client)).

## Limits

- Request bodies: 1 MiB, unless a route says more (uploads: pictures 20
  MiB, subtitles 10 MiB, a backup to restore from 64 GiB, one at a time).
- Lists in requests (ids to act on): 1,000 at most.
- Rate limits per token and address, generous for clients, tight for
  sign-in and codes ([accounts.md](accounts.md)); `429` with
  `Retry-After`.
- A request still running after 30 seconds answers what it has or `503`,
  except routes that say they take longer (uploads, streams).

## Headers

Every answer carries `X-Content-Type-Options: nosniff`,
`X-Frame-Options: DENY`, `Referrer-Policy: same-origin`,
`Cross-Origin-Opener-Policy: same-origin`, `X-Robots-Tag: noindex,
nofollow` (no search engine lists the server or anything it sends,
[web.md](web.md#shape)), and on the web client's pages
and its service worker a `Content-Security-Policy` that loads only the
server's own scripts, styles and workers. Answers over the server's own
HTTPS ([ops.md](ops.md#ports)) carry `Strict-Transport-Security` too, as
ops.md says. CORS is answered only where a route says so, never with
`Access-Control-Allow-Credentials`. Under `/api/v1`, in version 1, that's only
the keyed media addresses ([playback.md](playback.md#streams)), since the
web client is served by the server itself and casting receivers fetch
media from other origins. Beside it, the check from away's signed answer
([remote.md](remote.md#from-away)) and the Jellyfin-compatible API, except
signing in and passwords ([jellyfin.md](jellyfin.md#other-origins)), answer any origin.

The web client names its browser on each request with `X-Bosh-Device`
(its own device id, the one it plays with): a queue's entry added from it
then says the name the person gave that browser
([playback.md](playback.md#an-accounts-devices)), else its browser and
system from `User-Agent`. It's the browser's own word, used for nothing
else.

## The profile a request is for

A browser's tabs share one session, and any of them can switch its
profile ([accounts.md](accounts.md#switching-profile)). A request begun
before a switch in another tab would then be answered, or change
something, as a profile it was never meant for. So a request can name the
profile it's for:

- **How**: `X-Bosh-Profile` with the profile's id, or `for_profile` in the
  query for an address the browser opens itself, with no header of the
  page's (an `EventSource`). With both, the header counts. An id that
  can't be read answers `bad_request` (400).
- **Refused**: while the session is on another profile, the answer is
  `profile_switched` (409), with no `details`: it says neither which
  profile the session is on nor whether the one named exists. The route
  isn't run: nothing is read, written or counted as administration being
  used.
- **No gap**: the profile is compared on the session's own record each
  time the request reads it. A switch that comes while a change's body is
  still arriving is seen by the read the route goes by, and refused too.
  One that comes just after a change was made leaves it made, and its
  answer says so.
- **A check, never a choice**: the session's profile decides what a
  request may see and do, whatever it names.
- **Naming none** isn't checked: other clients, and addresses that carry a
  key of their own. Nor is a request with no session cookie (a token, an
  app).
- **Streams** (the events, the logs being followed) are refused as they're
  opened, and one already open ends within 30 seconds of the switch.
- The remote control's socket names none as it opens: it
  [switches in place](#remote-control). Each command it's sent can name
  one (`profile`), refused with `profile_switched` the same way. One that
  names none is refused only where the command is itself what finds the
  switch.

What the web client names, and what it does when it's refused, is in
[web.md](web.md#two-tabs-one-session).

## The OpenAPI document

- Generated from the server's Rust types and routes (`utoipa`), never
  written by hand, so it can't drift from the code. It's committed as
  `crates/api/openapi.json`, and a test fails when the code and the file
  differ (`BOSH_WRITE_OPENAPI=1 cargo nextest run -p api
  the_served_document_is_the_committed_one` writes it).
- Served at `GET /api/v1/openapi.json`, made when it's first asked for,
  in the background, and then kept; and attached to each release as
  `bosh-<version>-openapi.json` ([practices.md](practices.md#releases)).
- Carries, for each route: its access (`x-access`), its errors, its
  listing's sorts and filters where they're fixed, and examples.
- The TypeScript client library for the web client is generated from it
  in the build, and the web client uses nothing else to reach the server.
  Kotlin and Swift libraries follow with the native apps.
- CI checks that a change to `v1` only adds, against the last release's
  document.

## Box sets

Proposed for box sets ([catalog.md](catalog.md#box-sets)). Every answer is
the profile's view: films it may not see are left out, and a box set with
none answers `404`, as a work it can't see does
([catalog.md](catalog.md#who-sees-a-box-set)).

| Route | Does |
|---|---|
| `GET /libraries/{id}/box-sets` | The library's box sets for the profile, those with two of its films the profile may see, by name; a listing ([Listings](#listings)) by name, with `total`. Each: `id`, `name` (TMDB's, as given), `poster` (the chosen one, else the set's own from TMDB, else the cover the server composes from its films the profile may see), `have` (films the profile may see, in any library it sees), `of` (TMDB's count, only for a profile that sees the whole server), `hidden` (administrators only; hidden ones are listed only to them) |
| `GET /box-sets/{id}` | One box set: the fields above, `summary`, `backdrop` (the chosen one, else the set's own from TMDB, else its first film's here, or none when None was chosen), and `parts` in release order. A part here is `{ "work": {…the work's card} }`; one the server doesn't have, given only to a profile that sees the whole server, is `{ "missing": { "title", "year" } }`, TMDB's, with no picture |
| `GET /works/{id}/box-set` | The box set a movie is in, as above with its `parts` trimmed to the works here, and `current` marking this one; `204` when it's in none, or the profile sees no other of its films and doesn't see the whole server; a hidden one is `204` to everyone |
| `PATCH /box-sets/{id}` | Administrators (`manage`): `poster`, `backdrop` (each a pick: `{ "kind": "tmdb" }`, `automatic`, `none` for a backdrop, `{ "kind": "work", "work" }` for a poster, or `{ "kind": "picture", "picture": "<hash>" }`, one added at `/artwork/pictures`) and `hidden`, any of them. Answers the box set. Its films and order aren't fields: sending them is `400`, naming them |
| `GET /box-sets/{id}/artwork` | Administrators: its poster's and backdrop's choices and what's chosen (TMDB's, the automatic one, each film's poster, the picture of its own) |
| `GET /box-sets/{id}/artwork/{kind}` | Its poster or backdrop as the profile sees it |

- **Playing one**: `POST /play` with `{ "box_set": "<id>" }` queues its
  films the profile may see in release order, from the first it hasn't
  watched, and names the box set as the queue's source.
- **Search**: `/search` gives box sets as their own kind, `box_set`, with
  `kinds=box_set` to ask for them alone.
- **Events**: a box set's change (its name, summary, parts, poster,
  hidden) sends everyone `box_set_changed` with its `box_set`
  ([Events](#events)).

## Collections

- **A library's collections**: `GET /libraries/{id}/collections` gives
  them a page at a time ([Listings](#listings)), with no `total`, in the
  order `sort` asks: `title` (A to Z by
  sort title, the default), `added` (newest first) or `updated` (last
  changed first: its name, summary, rule, order or works). `q` keeps
  those whose name has it in it, case aside, or a word starting with each
  of its words, in any order and accents aside too, a built-in one's by
  the name in the request's language; up to 200 characters. An order there isn't,
  or a longer `q`, is `422`.
- **Searching several libraries**: `GET /search/collections` takes the same
  `q` and one to eight comma-separated library IDs in `libraries`. Both
  are required. Missing or malformed parameters return 400 and a search
  longer than 200 characters returns 422. The array holds each library's
  first page in the order requested, up to 50 matches per library in
  title order. Each uses the same profile limits and language as the
  individual listing. A library that's gone or out of reach gets a 404
  in its slot. A failed read gets a 500 there. Both include `status`,
  `code`, `message` and the request ID so other pages can still be shown.
- **How long one runs**: a collection answered by itself, read, made or
  changed, has `runtime_minutes`
  ([catalog.md](catalog.md#how-long-a-list-runs)), as a playlist does. In
  a listing neither has it.
- **A collection's artwork**: each collection's `poster` (the one
  chosen, else the cover the server composes from its first works the
  profile sees, else none) and `backdrop` (the one chosen, else its first
  work's, else none) are served at `/collections/{id}/artwork/{kind}`.
  Administrators read the choices at `GET /collections/{id}/artwork` and
  choose with `PATCH` there (`poster`, `backdrop`: picks as a box set's,
  with `plex` for one a move brought and no `tmdb`). A picture to choose
  is added first: uploaded to `POST /artwork/pictures` (the picture as
  the body, a JPEG, PNG or WebP of at most 20 MiB) or fetched by
  `POST /artwork/pictures/link` (`{ "url" }`, http or https on the public
  internet), each answering `{ hash, address, width, height }`; it's seen
  at `/artwork/pictures/{hash}` and a composed cover at
  `/artwork/covers/{key}` (administrators).
- **A collection's works**: `GET /collections/{id}/works` is a listing
  ([Listings](#listings)), in the collection's order or by `sort`; the
  offset it once took is gone.
- **Changing one**: `PATCH /collections/{id}` saves everything sent or,
  when any of it is refused (a rule that can't be used, or `on_home` or
  `on_library_home` when those rows are full), nothing. The rule it has
  already, sent again, is as if left out: it isn't checked or written, for a
  playlist too. Making one with a place on full rows makes nothing either.
- **What uses one**: `GET /collections/{id}/uses` (administrators) gives
  the smart `collections` in libraries the profile sees and the profile's
  own `playlists` whose rules name it, by title, and how many `others`
  there are: other people's playlists, which are private
  ([catalog.md](catalog.md#smart-rules)). The client asks before deleting
  one.
- **Making a smart one a list**: `PATCH /collections/{id}` and
  `PATCH /playlists/{id}` with `"rule": null` keep what the rule finds
  then ([catalog.md](catalog.md#smart-rules)). A playlist that's a list
  already isn't changed by it. A rule this version of the server can't
  read answers `422` `rule_unreadable`, and a collection's that finds more
  than 1,000 titles `422` `invalid`; nothing is saved.
- **Making a list smart**: one a smart collection or playlist names answers
  `422` with `details.part` `rule` and an empty `details.condition`, and a
  message naming what uses it ([catalog.md](catalog.md#smart-rules)).
- **A rule the server can't read**: `rule_unreadable` is true on a playlist,
  and in a collection's `made`, with no `rule`. It's still a smart one.
- **Moving one**: `PUT /collections/{id}/works/{work}/position` and
  `PUT /playlists/{id}/entries/{entry}/position` take `{ "index": n }`
  (from 0; past the end is last) or `{ "after": "<id>" }` (right after
  that work or entry), one of them. A list shown a page at a time moves by
  `after`, so what isn't loaded stays where it is.

## Route families

Where each family is specified. Every route that's built is in the
OpenAPI document; a family or route marked *not built* is specified but
not served yet.

| Family | Path | Spec |
|---|---|---|
| Server | `/server`, `/server/settings`, `/server/sign-in-art`, `/server/setup`, `/server/backups`, `/server/logs`, `/server/history` | This page; settings with each part; first-run setup in [web.md](web.md#first-run-setup); backups and logs in [ops.md](ops.md); how long plays are kept in [ops.md](ops.md#history-and-the-dashboards-numbers) |
| Health | `/health/live`, `/health/ready`, outside `/api/v1` | [ops.md](ops.md#health) |
| The check from away's signed answer | `/.well-known/away-check?nonce=…`, outside `/api/v1`: no sign-in, rate limited per address (30 a minute), answering any origin | [remote.md](remote.md#from-away) |
| Signing in, account, profiles, sessions, apps | `/auth/…` (single sign-on's `/auth/sso/…` among them), `/me`, `/account/…` (its sessions, sign-in and links, app passwords, the apps signed in and Jellyfin apps), `/profiles/…` | [accounts.md](accounts.md) |
| Everyone's accounts, invitations, single sign-on's provider | `/accounts/…` (their links among them), `/invitations/…`, `/sign-in/providers/…` | [accounts.md](accounts.md) |
| Limits and labels | `/profiles/{id}/limits`, `/profiles/{id}/sees`, `/labels`, `/works/{id}/labels`, `/limits/ratings` | [accounts.md](accounts.md#limits) |
| Quick Connect approval | `/quick-connect/…`, `/other-apps/settings` | [jellyfin.md](jellyfin.md#quick-connect), [accounts.md](accounts.md#quick-connect-approval) |
| Libraries, works, shows, people, search | `/libraries/…`, `/works/…`, `/shows/…`, `/people/…`, `/search`, `/folders`, `/artwork/…`; a work's related works as poster cards, `GET /works/{id}/related` (`limit` 1 to 60, 20 unless asked; a film's box set left out, as Part of shows it) | [catalog.md](catalog.md), [More like this](catalog.md#more-like-this) |
| Matching by hand | `/metadata/candidates`, `/metadata/posters/…`, `/works/{id}/match`, `/libraries/needs-match/…`, `/libraries/close-calls/…` | [scanning.md](scanning.md#needs-a-match), [web.md](web.md#a-works-page) |
| Background work | `/libraries/background/…`, `/libraries/{id}/background/{kind}`, `/works/{id}/previews` | [scanning.md](scanning.md#background-work) |
| Jobs | `/jobs`, `/jobs/kinds/…`, `/jobs/runs/…`, `/jobs/stats`, `/jobs/busy` | [web.md](web.md#activity), [overview.md](overview.md#work-and-the-scheduler) |
| Activity | `/activity/sessions` (with `/activity/sessions/count` for the sidebar), `/activity/server`, `/activity/dashboard`, `/activity/history`, `/activity/downloads` (with `/activity/downloads/count` for its tab), `/activity/sending` | [web.md](web.md#activity), [ops.md](ops.md#metrics) |
| Home and rows | `/home`, `/libraries/{id}/home`, `/rows/home`, `/libraries/{id}/rows` | This page; rows in [catalog.md](catalog.md#pinned-rows) |
| People's data | `/works/{id}/watched`, `/works/{id}/hidden`, `/works/{id}/rating`, `/works/{id}/my-list`, `/my-list`, `/shows/{id}/watched`; a play's place is reported through `/playback/{id}/report` | [catalog.md](catalog.md#peoples-data) |
| Collections, playlists | `/collections/…`, `/playlists/…`, `/rules/count` | [catalog.md](catalog.md#collections-and-playlists) |
| Box sets | `/libraries/{id}/box-sets`, `/box-sets/…`, `/works/{id}/box-set` | [Box sets](#box-sets), [catalog.md](catalog.md#box-sets) |
| Playback | `/play`, `/play/ahead`, `/playback/…`, `/devices/…`, `/streams/…`; `/time` | [playback.md](playback.md) |
| Converted downloads | `/conversions/…` (an ask names its `device` and the one it comes from, `from`: 403 `not_there` where the profile doesn't download, `not_sent` for another device when it may not start downloads from another device; the list adds every other profile's, `others`, with titles, for a profile that may manage everyone's downloads, which also cancels them; each download's `fetched_bytes`, from its device's last check-in, and while converting `left_ms`, how long it has left at its rate so far; `GET /conversions/usual`, the subtitles several works' downloads have when none are asked for, for the `device` named; `GET /conversions/sizes`, the sizes a `work`'s download can be made at for a `device`, refused as an ask for it would be; `POST /conversions/{id}/again`, with `from`, asks anew for one of the profile's failed downloads with what it was first asked with, the failed one going as the new one is made: 404 for another profile's, 409 for one that hasn't failed), `/devices/{id}/downloads/…`, `/devices/{id}/played`, `/downloads/{key}/…`; one of the account's devices, `GET /devices/{id}` (any profile; every signed-in browser's record, `keeps_downloads` saying whether it's a target, [playback.md](playback.md#an-accounts-devices)); renaming a device and its "remove once watched", `PATCH /devices/{id}`, and removing one, `DELETE /devices/{id}` (a profile that may manage everyone's downloads, but any profile renames the browser it's using, 403 `not_manager` for the rest; `GET /devices` lists those that keep downloads and Jellyfin apps', and says `may_manage`, `may_send`, `any_device` (the profile downloads on any device, not only chosen ones), and each device's `kind`, `browser` or `app` (a Jellyfin app's, with its `app` named, never a target), `may_download` and `downloads` by profile, and, for a manager, `chosen`: the profiles that download only on chosen devices, with those devices, what removing one leaves each with); a check-in is answered only for a device that said it keeps downloads (404 otherwise, for it to say so again: a browser removed that connects again before checking in), and covers the account's other profiles' downloads for the device too (`others`, `others_bytes`), which it reports only `on_device` (403 `not_yours`), gives each profile's `offline_days` beside its `play_until`, and, for one of the profile's own to collect, what the device keeps to show it offline (`about`: its show, length and its pictures' addresses), and, for one to collect or kept there, what the profile has seen of it (`viewing`: its resume point, whether it was watched, whether a queue would begin it, and where it counts as watched); a profile's download permissions and offline limit, `downloads`, `download_devices`, `send_downloads`, `manage_downloads` and `offline_days` in its limits, which also say whether the profile is the `main` one and `has_pin`, and list the account's `devices` a profile may be allowed (managing refused, `limits.invalid.manageWithLimits`, under any limit on what the profile sees; the main profile's `downloads` off turns downloads off for the whole account); the queue in Activity, `/activity/downloads`, each with its work's `picture`, and the space in use and the budget, `in_use_bytes` and `budget_bytes` (`activity_downloads` on the event stream); the space for them, `conversions_budget_gb` in `/playback/settings`, with what's in use, `conversions_in_use_bytes`, and when a disk is low, `low_disk_gb` and `low_disk_percent` (null sets either back; `low_disk_at_most_gb` and `low_disk_at_most_percent` say how far they go); a device says what it is with `PUT /devices/{id}`: its name, `keeps_downloads`, and `decodes`, the HEVC it plays (`hevc`, `hevc10`; left out, none), which no answer repeats | [playback.md](playback.md#converted-downloads) |
| Synchronized playback | [Saved device groups](#saved-device-groups) and [sessions](#synchronized-sessions) under `/playback/` | [playback.md](playback.md#synchronized-playback) |
| Casting | `/cast`, `/cast/…` | [casting.md](casting.md) |
| Network | `/network/settings`, `/network/devices/…`, `/network/airplay-pairings/…` (casting), `/network/places/…`, `/network/proxies` (`you.untrusted` when this request came through a proxy the owner hasn't named, `home_if_removed` on one whose clients would all count as at home off the list, `suggested` for a proxy to review, its `gateway` when it's Docker's gateway, as [Named proxies](remote.md#named-proxies) says); Bosh's address, `/network/address` (`PUT` the owner's alone, 403 `address.ownerOnly`, and 409 `address.setByEnvironment` while the environment sets it, `set_by`), its latest daily DNS result (`daily`), the owner’s one-time prompts (`POST /network/address/offer` with `"phone"`, `"quick"` or `"invite"`), the proxy its checks ask about (`untrusted` and `home_proxy`, as `suggested`), its checks, `/network/address/away-check` (`again`, `told`; `away.outcome` is `untrusted_proxy` or `proxy_silent` for one that neither passed nor failed; `home.outcome` may be `proxy_silent` too) and `/network/address/home-check/…` (409 `address.notAtHome` for a browser away) | [casting.md](casting.md#network), [ops.md](ops.md#places-for-addresses), [remote.md](remote.md) |
| The phone's check from away | `/away-check/start`, `/away-check/{id}/download`, `/away-check/{id}/report`: no sign-in, the check's id or code its key; `result` is `through_proxy` or `proxy_silent`, with nothing about the proxy, when the server can't tell where the phone is; 404 for one the server doesn't know, 410 once it ran out, 429 past 10 a minute per address | [remote.md](remote.md#from-away) |
| Live TV | `/live/…` | [live.md](live.md) |
| Requests and wants | `/wanted`, `/requests`, `/requests/…`, `/search/everywhere`, `/not-here/…`, `/libraries/{id}/import-target` | [automation.md](automation.md#the-api) |
| Radarr and Sonarr | `/automation/hooks/{connection}/{key}` (webhooks by key), `/connections/{id}/webhook`, `/connections/{id}/fulfiller` and `/connections/fulfiller/test` (administrators) | [automation.md](automation.md#the-api) |
| Following and calendar | `/works/{id}/follow`; planned: `/calendar`, `/calendar/feed`, `/calendar/feed/{key}.ics` | [automation.md](automation.md#the-api) |
| Integrations and connections | `/integrations` (the kinds), `/connections/…` | [integrations.md](integrations.md) |
| Moving in | `/moving-in/plex/…` | [moving-in.md](moving-in.md) |
| Sources and pairings | `/locations/…`, `/pairings/…`, *not built* (a library's folders are `/libraries/{id}/locations/…`) | [sources.md](sources.md), [federation.md](federation.md) |
| Notifications | `/notifications`, `/notifications/…`, `/server/updates` | [notifications.md](notifications.md#the-api) |
| Events, remote | `/events`, `/remote` | This page |
| The OpenAPI document | `/openapi.json` | [This page](#the-openapi-document) |

For [email invitations](accounts.md#email-invitations), `POST /invitations`
accepts an optional `email`. Creation returns the copyable path even when
delivery fails. The invitation reports `delivery` separately (`sent`,
`failed`, `limited` or `unknown`). Only `failed` and `limited` allow
`POST /invitations/{id}/retry` with the original code. The emailed link
adds a random fragment. The client sends it as `token` with `code` in the
body of `POST /auth/invitations/prefill`. Joining with a password or a
provider accepts an optional `email` for separate verification.

The federation protocol between servers (`/federation/v1/…`) is a separate
API, specified in [federation.md](federation.md), never reachable with a
client's token. The Jellyfin- and Plex-compatible APIs are separate too,
on the same port ([jellyfin.md](jellyfin.md), [plex.md](plex.md)).

## Open questions

None at the moment.
