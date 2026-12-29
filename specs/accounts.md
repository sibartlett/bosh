# Accounts

Status: **draft**. Expect changes. Built so far, in `crates/accounts`: the
first account with the setup code, passwords, signing in with them,
sessions, their list and ending them, accounts and profiles, roles,
invitations, PINs, switching profile, disabling and deleting, and
confirming for administration (phase 1b's server side). And, in
`crates/limits`, profiles' [limits](#limits): kept per profile, read and
set through the API by administrators and an account's main profile, a
main profile's capping its other profiles', given to a new profile from
its main profile's and to an invitation's new account, and applied in the
catalog's queries everywhere a work shows, in playback and casting; "What
… sees" with its count, summary and Check a title. And Quick Connect, approved in
the web client, and app passwords, with Account → Apps and devices
([Apps and tools](#apps-and-tools)). Two-step sign-in, single sign-on
through OpenID Connect and Tailscale, passkeys, [account email](#account-email) and
[email invitations](#email-invitations) are built. The data download and tool tokens are planned.
Meets ACC-1 to ACC-5 in the [overview](overview.md#accounts-acc), and the
accounts' side of API-1 and JF-3. Starts from Pley's accounts, sign-in and
apps (its SECURITY.md and the sign-in parts of its API doc), simplified
where Pley grew rules one case at a time.

Who can use the server, how they sign in, what each of them may see and do,
and the tokens apps and tools hold. Everything here is the `accounts`
crate's; the catalog applies the limits in its queries
([catalog.md](catalog.md#access)).

Contents: [Accounts and profiles](#accounts-and-profiles) · [Roles](#roles)
· [Limits](#limits) · [First start](#first-start) ·
[Invitations](#invitations) · [Passwords](#passwords) · [PINs](#pins) ·
[Passkeys](#passkeys) · [Single sign-on](#single-sign-on) · [Two-step
sign-in](#two-step-sign-in) · [Sessions](#sessions) · [Switching
profile](#switching-profile) · [Confirming for
administration](#confirming-for-administration) · [Apps and
tools](#apps-and-tools) · [Scopes](#scopes) · [Quick Connect
approval](#quick-connect-approval) · [Apps and devices](#apps-and-devices) ·
[Disabling and deleting](#disabling-and-deleting) · [Moving in](#moving-in)
· [Security](#security) · [Open questions](#open-questions)

## Accounts and profiles

- An **account** is a way in: a sign-in name, a password or an identity
  from a [single sign-on provider](#single-sign-on) (or both), and two-step
  sign-in where it's on. It belongs to a person or a household.
- A **profile** is who is watching: a name, a picture, a language (and
  one to show Bosh in where Bosh isn't in its own, [web.md](web.md#languages)), a PIN if
  it has one, its limits, and its own data (progress, watched, ratings, My
  List, history, playlists). Every account has a **main profile**, its
  holder's, and as many more as the household needs (at most 50 in all, a
  bound only so input stays bounded; the account says it,
  `profiles_at_most`).
- Tokens and sessions are for one profile of one account. What someone sees
  and does is always their profile's.
- Friends on paired servers have no account here: a pairing shares with a
  server, not a person ([federation.md](federation.md)).
- An account is **home** when an administrator marks it so: the household
  living with the server, as against friends elsewhere. Home accounts' profiles
  cast to the devices on the server's network ([casting.md](casting.md)).
  The owner's account is always home. Home is the account's, never a
  profile's: every profile of a home account is home.

| | Account | Profile |
|---|---|---|
| Sign-in name, password, two-step | Yes | No |
| [Email address](#account-email) (optional, verified separately) | Yes | No |
| Name, picture, language, PIN | – | Yes |
| Theme, font set and text size ([Appearance](#appearance)) | – | Yes |
| Role, limits | – | Yes |
| Watch state, lists, history, playlists | – | Yes |
| Sessions, app tokens | Belong to the account, act as one profile | – |

## Account email

One optional address belongs to the account. The owner's setup and
Settings → Users → Make an account both offer it. Leaving it blank
works even if the server can send email. An address supplied at creation
starts unverified. It does not change the sign-in name, prove identity,
link accounts, enable email sign-in or grant recovery. Never infer it
from the identity provider. A shared mailbox does not join accounts.

- Only the account's main profile manages email on **Account → Email**.
  This page is available even before a mail server is connected.
  An administrator can suggest an address at creation but cannot later
  view or replace another account's address through administration.
  Require fresh confirmation of the same account for adding, changing,
  canceling a change or removing, including its second step or provider
  where applicable. A household PIN or administrator confirmation is
  insufficient. A provider confirmation for Email is good for one
  change within two minutes in the same session. Switching profiles,
  a new password or unlinking the provider clears it. If the provider didn’t check a second factor, Bosh still
  asks for the account’s second step where enabled.
- Keep one pending address alongside the verified one. Continue to use
  only the verified address until its replacement is confirmed. Canceling
  a change keeps the old one. Removing email clears both addresses and
  ends email delivery immediately. Recheck the current verified address
  before sending queued notifications.
- Without a [mail server](integrations.md#mail-server) or a configured
  [HTTPS address](remote.md#one-address), keep a new address
  pending. Once connected, offer **Send verification link**. With mail
  configured, request verification on creation or change. Failed delivery
  leaves the account usable and the address unverified. Making an account
  doesn't wait for the mail server. Retrying and
  resending are subject to sender, recipient and server limits.
  Verification is independent of notification audiences and quiet hours.
- Issue a single-use verification link bound to the account and pending
  address, expiring after 24 hours. Sending another, editing, canceling,
  removal or account deletion invalidates earlier links. If the new
  message is refused, held by a limit or can't reach the mail server, a
  link before it that hadn't expired works again. If the connection was
  lost once sending began, the message may have arrived, so the new one
  stays. Store only a digest of the token. Keep tokens and addresses out of logs and audit
  details. Use Bosh's configured address for both HTML and plain text.
- Opening the link does not change the account or create a session.
  Require the matching signed-in account's main profile and an explicit
  confirmation. Check the link again when confirming and replace the
  verified address atomically. Invalid links reveal no address. Offer
  a fresh link on Account → Email. Never use an unverified address for notices.

## Roles

Each profile has one role:

| Role | May |
|---|---|
| **Owner** | Everything an administrator may, and make or unmake administrators. One per server: the main profile of the first account |
| **Administrator** | Manage libraries, connections, Live TV, automation, accounts and invitations, and see everyone's activity, but the owner's and administrators' sessions ([Sessions](#sessions)) |
| **Member** | Use what their limits allow; request titles where the Wanting limit lets them (phase 7) |

- Administration asks the account's password again, however the session
  reached the administrator's profile ([Confirming for
  administration](#confirming-for-administration)).
- Administration happens in the web client, and through a token with the
  `server` scope from the server's own native apps later
  ([Scopes](#scopes)); never through the Jellyfin-compatible API.
- The owner can hand ownership to another administrator, from their own
  session, with their password (and code). It goes to the main profile of
  another account, not disabled; the owner's profile becomes an
  administrator, and the new owner's account is home. Only an account
  with a password can be given it
  ([Accounts without a password](#accounts-without-a-password)).
- Only the owner changes the reverse proxies the server trusts, which
  decide whose address is believed ([remote.md](remote.md#named-proxies));
  other administrators read them.
- Only the owner makes or unmakes administrators. A profile is an
  administrator only where its account's main profile is one, so a
  member's household can't hold one; making a main profile a member makes
  its account's other administrators members too.
- An account holding an administrator is managed (renamed, disabled,
  deleted, its password set, its sessions seen and ended) only by the
  owner; other administrators manage members' accounts. Nobody disables
  or deletes their own account, or the owner's.
- **The household first**: another profile of one's own account is its
  main profile's to look after, whatever one's role. An administrator's
  profile that isn't its account's main one reaches its account's other
  profiles as any other profile does (`not_yours`), never as an
  administrator; administration is for other accounts. The account's
  downloads and devices are for the profiles that manage them, as their
  limits say (Downloads, under [Limits](#limits)): the main profile
  always, and the others it lets ([playback.md](playback.md#converted-downloads)).

## Limits

Each member profile has limits, set by an administrator (and, for an
account's other profiles, by its main profile within the main profile's own
limits). A new profile starts with its main profile's limits (an
administrator's are none: every library and rating), to be narrowed from
there, except Wanting, which starts off and only an administrator turns
on:

| Limit | Meaning |
|---|---|
| Libraries | Which libraries it sees (all, or some) |
| Age limit | The oldest age a work may be rated for: picked as a rating in a country's system, as a plain age, or following a birthday ([Age limits](#age-limits)); unrated works by choice |
| Labels | Works with these labels hidden, or only works with these labels shown |
| Live TV | Whether it watches Live TV, which channel groups (all, and new ones as they're added, or some), whether it records ([Live TV](#live-tv)) |
| Wanting | From phase 7: whether it may request titles, sent straight to Radarr or Sonarr; off for a new profile, and set only by an administrator; an administrator's main profile always may, and its other profiles, whose limits can't be set, may not ([automation.md](automation.md#phase-7-requests-through-radarr-and-sonarr)); from phase 8, the approval rules for its requests ([automation.md](automation.md#phase-8-approvals)) |
| Streams | How many it plays at once (default 3), and whether away from home |
| Conversion | Whether its playback may be converted, and its highest quality away from home |
| Subtitles | Whether it may add subtitles to copies, uploaded or fetched from a subtitle provider (on by default; [playback.md](playback.md#subtitles)) |
| Downloads | Whether, and where, it may download copies, as they are or converted smaller ([playback.md](playback.md#downloads)); in the web client, converted ones only, with conversion allowed too: three permissions, download on (`downloads`, `download_devices`), start downloads from another device (`send_downloads`) and manage everyone's downloads (`manage_downloads`), as [Downloads](#downloads) says. For a profile with an age limit or a PIN, an offline limit: how many days (1, 3, 7, 14 or 30) its downloads play without the device checking in; none unless set, and cleared when its main profile or an administrator removes the PIN of a profile without an age limit (the main profile removing its own lifts the limit its other profiles are held to; a profile removing its own PIN keeps the limit, which saves back unchanged; decided by the owner, #567) (`offline_days`; another profile's may be set past its main profile's, which then applies: the tighter of the two always does; [playback.md](playback.md#converted-downloads)) |

- Limits narrow, never widen: a profile sees a work only when every limit
  allows it.
- Limits apply everywhere: listings, search, counts, streams, the event
  stream, the Jellyfin-compatible API, Live TV's guide. Hidden works
  answer as if they didn't exist.
- Only administrators and an account's main profile see labels and a
  profile's limits, so a child doesn't read what a label says. No response
  to any other profile carries labels, limits or a birthday, an error's
  included.
- Limits are kept as one JSON value per profile (`profile_limits`); one
  that can't be read is the tightest there is, no library at all, so a
  damaged row hides rather than shows. An administrator's profile has
  none, and none can be set for it.
- **Who sets them**: an administrator, any member profile's; an account's
  main profile, its other profiles' (never its own), but for Wanting,
  which only an administrator sets, and only within its own: no library it doesn't see, no age past its own, unrated works only
  if it sees them. What a profile sees is its own limits and its main
  profile's together, so a main profile narrowed later narrows its other
  profiles at once.
- **Changes apply at once**: to the next request of every session and
  token of the profile, and to what it plays: a session playing a work or
  copy its limits (or a label, or a rating) no longer let through ends, a
  cast's and a Jellyfin app's included, and a file response being sent
  for it stops short, as do those of its sessions ended already, forgotten
  or not, for as long as they're sent. A rating changes by an edit, a match
  (a work merged into another is read as that one), a refresh, a scan,
  a move from Plex (its edits and labels), the server's country or (for a
  birthday) its time zone, and each is checked against what plays once
  it's written (a scan's once it has written its NFOs, before it reads
  pictures, and not again as it ends; a move's as each library's edits
  are done, or the step stops short, when it changed a rating, its
  country or a label; a match fixed whatever came of it, a client gone
  before the end included: a show and its seasons are one write, so one
  that fails changes nothing).
  A play starting as limits change reads them again before it ends the
  device's session, and again just before its session takes the device's
  place: a change made before that last read is seen then, one being made
  as it's read is waited for and read as made, one made
  after it but before the session is held has it read them again, and one
  after finds the session to end. Limits saved, labels and ratings set by
  hand, a match fixed (once the provider has answered) and the server's
  country or time zone are told before they're written, so none slips between the write and the
  telling; ratings matching, a refresh, a scan or a move wrote are told
  as each library's batch is. Only a change that may touch the play counts: a
  profile's own limits, its account's main profile's, ratings in a
  library its work, season or show is in (a label or a rating set by
  hand counts in the work's libraries), a match fixed, the country or the
  time zone. A play waits at most 5 seconds in all, counted from when it
  first waits. So none starts once on the old limits, and a play
  they refuse leaves the device's session playing (unless they keep
  changing as it starts: after three reads, it's held and checked once it
  runs). A copy they no longer reach gives way to another copy of the
  work they do (a copy asked for by name to the server's choice among
  them); with none, the play is refused as a work that isn't there. Limits that can't be read refuse a play, and a change to or a
  look at a queue, with its own reason (`limits_unreadable`), not as an
  error of the server's.
- **Labels on works**: administrators add and remove a work's labels, and
  list the server's. A label is up to 255 characters, a work has 50 at most,
  and they're matched without regard to ASCII case. Merging two works
  keeps both's labels, past 50 if need be, since one dropped could show
  what it hid; such a work's labels can be taken off, and none added
  until it's back within 50. The rules, in order:
  1. A **hidden** label hides the work, whatever else.
  2. With **"only show works with these labels"**, a shown label is needed
     and is enough: it shows a work above the age limit or unrated.
  3. Otherwise the age limit decides, and a shown label lets through what
     it would keep out (**"as well as the rest"**). With no age limit,
     shown labels in this mode do nothing: the editor offers "only" then.
     Shown labels left over from an age limit taken off do nothing either.

  Labels go on movies, shows, seasons and episodes (an extra goes by
  its top-level work's). On a season or an episode a label only hides:
  a hidden label on one episode hides just it, on a season its
  episodes, while a shown label counts on the show alone, so an
  episode's own label never lets it past an age limit or "only"
  ([catalog.md](catalog.md#access)). A file of several episodes is hidden
  whole when one of them is.
- **Streams and conversion** apply in playback: a profile's streams at
  once, and without conversion, only a copy that plays as it is (else
  `limit_reached`, `no_conversion`). Away from home and its quality are
  kept until remote access tells home from away (phase 1d); Live TV's
  limits (watching, channel groups, recording) are kept and applied, as
  Live TV was built ahead of phase 3 ([Live TV](#live-tv)); downloads
  apply to converted downloads and the Jellyfin-compatible API's
  ([playback.md](playback.md#downloads)), and subtitles are kept until
  that feature comes.
- **What … sees**: for an administrator or the main profile, how many works
  the profile sees of all, its limits (and its main profile's that come
  first) in words, the age said once: set by a rating, the rating and its
  country, and the age only where the rating's name doesn't carry it
  ("Works rated up to R in the US, about age 17."); set by an age or a
  birthday, the age, and the server's country's rating for it where its
  name doesn't carry the age ("Works rated for age 9 and under (PG in the
  UK)."), a birthday adding when it goes up; what it can do, Requests
  among it for an administrator once a library takes requests or while
  Wanting is on ("Requests films and shows.", "No requests."); and Check
  a title: a search among the works the one asking sees, each with
  whether the profile sees it and why, in order. An episode hidden with
  another in its file says so, naming the other where the one asking sees
  it: "It's in one file with “Pilot”, which Robin doesn't see."
- **The API**: `GET`/`PUT /profiles/{id}/limits`, `GET /profiles/{id}/sees`
  and `/profiles/{id}/sees/check?q=`, `GET /labels`,
  `PUT /works/{id}/labels`, and `GET /limits/ratings` (each country's
  ratings, with the age each is for and what it means, "Suitable for
  all", in the request's language, for the editor). To a member, a profile
  of another account answers `not_found`; one of the same account the asker
  may not manage, `forbidden`. An administrator reading or changing the
  limits of a profile on another account
  [confirms first](#confirming-for-administration); on their own account
  they don't.
- The limits decide what the server shows, not what's on the disks: anyone
  who can read the media folders sees everything.

### Live TV

- **Watch Live TV**, on by default. Off, the profile has no Live TV in
  its navigation, no Live TV now on Home, and no channels in Jellyfin's
  apps.
- **Channel groups**: every group (and new ones as providers add them),
  or only the chosen ones. A channel shows when its group is allowed;
  Favorites and Recently watched only ever hold channels in those groups,
  and a channel no longer allowed drops out of them. A group the main
  profile can't see can't be chosen for its other profiles. Hidden
  channels and groups ([live.md](live.md#the-lineup)) are nobody's.
  With thousands of groups ([live.md](live.md#a-large-lineup)), the
  chosen ones are chips above a picker: find, and regions with a
  checkbox for all of a region's groups.
- **Record**, on by default for main profiles and off for others. Off,
  the profile watches but has no Record, Record series or Recordings tab;
  its recordings, should it have any from before, keep recording until an
  administrator or its main profile stops their rules.
- In "What … sees": "Live TV: Kids only, without recording".
- An administrator's profile always has all of Live TV.

### Downloads

Decided in #492 and #567; built in DL4b (the server) and DL4d (the web
client; the screens are DESIGN.md's
[Who may download where](../DESIGN.md#who-may-download-where)). Devices
that keep downloads are the account's, not a profile's
([playback.md](playback.md#converted-downloads)), and three permissions
say what each profile may do with them:

- **Download on** (the device in use): off (`downloads` false), any
  device (devices added later too; `download_devices` null), or only
  these devices (`download_devices`, up to 64 of the account's devices
  that keep downloads; one added later isn't on it; one removed is taken
  off every profile's list, and one forgotten after a year unseen is
  dropped as the profile's limits are next saved). Jellyfin apps the
  account signs in to are on that list too, each known from its sign-in
  (its app and device, "Swiftfin · iPad"), so a profile allowed only on
  the iPad can be allowed to download in Swiftfin there as well; they
  keep downloads of their own and cannot be sent one by Bosh
  ([jellyfin.md](jellyfin.md#downloads)). A list with none
  chosen is off. Off, the profile has no Download and no Downloads page,
  and no downloads of any kind: none in Jellyfin apps either, as they
  are. A list of only Jellyfin apps counts as off for Bosh's own
  downloads (no Download, no Downloads page, neither sending nor
  managing, no offline limit). An allowed app can download for itself,
  including a smaller copy [requested in Moonfin](jellyfin.md#smaller-copies-in-moonfin)
  if conversion is also allowed (owner decision 389 in #492). The profile's
  limits say so: "Only Jellyfin apps: no downloads in Bosh." The server
  holds it so (decided by the owner, #567): Bosh downloads asked are
  refused, check-ins collect nothing for it, and the sending and
  managing it keeps stored apply again once a device that keeps
  downloads is on its list ([playback.md](playback.md#converted-downloads)).
- **Start downloads from another device** (`send_downloads`): on or off. On, Download on one
  device may be for another, only one the first permission allows. There's
  no "any device": a download is always for one.
- **Manage everyone's downloads** (`manage_downloads`): see and remove every
  profile's downloads, with their titles; rename and remove the account's
  devices; and choose which remove downloads once watched. Never for a
  profile with any limit on what it sees, its own or its main profile's
  (an age limit, only some libraries, labels hidden or shown only), as
  managing would show it other profiles' titles past them: refused at
  save, with a reason, and such a limit set later turns it off (taking the limit off
  again doesn't turn it back on). Nor while downloading is off: there's
  no Downloads page to manage from. Without it, a profile
  sees only its own downloads, and of other profiles' on a device only
  how much room they take, together.
- **Who sets them**: the account's main profile, for its other
  profiles; an administrator, for any account's. A profile that manages
  without being the main profile can't give managing. The main profile
  always has all three, shown and not set, but for managing under a
  limit on what it sees of its own, as above; so does an administrator's
  main profile, having no limits. An administrator's profile that isn't
  its account's main one doesn't manage, as its limits can't be set.
- **A whole account, off**: an administrator can turn downloads off for
  a member account, on its main profile's limits (its `downloads` off).
  Every profile on it,
  the main profile too, then has none of the three, shown held, and no
  downloads of any kind.
- **A new profile** downloads on any device, and neither sends nor
  manages.
- **A device collects every profile's downloads** for it, so no one
  waits on a profile switch, and shows each only to its own profile (and
  to those who manage). Another profile's there may only be reported
  collected or under way by it.
- **Changes apply at once**, as other limits do: a device taken off a
  profile's list, or sending turned off, refuses a download asked for it
  after (a menu drawn before says so); downloads already made stay until
  removed.
- In "What … sees": "Downloads on Study computer, iPad and Swiftfin on iPad
  only.", "No
  downloads.".

### Age limits

From Pley's. A limit is always an age underneath, however it was picked,
so every rule that reads it compares ages.

- **Three ways to set it**:
  - **A rating** in a country's system ("12A" in the UK, "PG-13" in the
    US), shown in that system's names; the server's country by default.
    Choosing another country's ratings, wherever a limit is set (a
    profile's, an invitation's, that of the accounts a sign-in provider
    makes), gives the highest there within the age in force, so it never
    loosens the limit: G in the US becomes U in the UK. Going back to a
    country, while the choice is open and no other rating is picked, gives
    the rating it had there, within the main profile's limit. Where a
    country's youngest is past the age (Portugal's M/3, for a limit of 0 to
    2), none is chosen ("Choose…") and the age stays in force until one is
    picked (an invitation or a provider's accounts are given it as an age);
    so too when a limit set another way becomes a rating. A country whose
    youngest is past the main profile's own limit isn't offered;
  - **A plain age** ("12"), for anyone who doesn't think in ratings; a
    limit no rating of the chosen system has (8 in the US) shows as an
    age;
  - **A birthday**: the month and year of birth (never the day). The limit
    is the profile's age, going up on the first of that month, and
    ending at 21. It's worked out each time limits are read, so it goes
    up without anything having to run. The month is the
    [server's time zone](ops.md#the-servers-time-zone)'s.
- **Reading a work's rating**: by the country it was given in
  (`rating_country`; [catalog.md](catalog.md#works)), since some ratings
  mean different ages in different countries ("A" is for all ages in
  Denmark and adults in India). A rating without one (typed by hand, a
  bare NFO value) is read as the server's country's. Pley's table of 29
  countries' ratings comes over, movies' and TV's apart where they differ
  (Canada's PG is 10 for a movie and 8 on TV); a country not in it goes by
  US ratings and the number in the rating. A rating the table doesn't
  have goes by its number too, so a bare age is that age however it's
  written ("16" is 16, and "06", as Plex owners often type it, is 6),
  and is shown as written.
- **The table** is kept by hand, from each country's classification
  board, in the spellings TMDB gives its certifications in. Tests hold its
  shape and list the ratings a limit can be picked as: one is added when a
  board adds it, never taken out or renamed, since a limit may name it.
  Works' ages follow a changed table at the next start.
- **A rating Bosh no longer knows** (one a limit names that the table
  hasn't now) holds the profile to works for all ages, never to none,
  until the limit is chosen again. The limits say so (`rating_unknown`),
  for the editor to ask for it, and "What … sees" says it in words.
- **Seasons and episodes** go by their show; **tracks and albums** are
  exempt; **audiobooks** go by their rating where they have one, and are
  otherwise unrated.
- **Unrated works** are hidden by default, or shown, as the limit says.
- **Labels** make exceptions: a label shown shows a work above the limit
  or unrated; a label hidden hides it whatever its rating, and wins over
  a label shown.
- **Who sees the birthday**: only administrators (and the account's main
  profile, for its other profiles). The profile itself, its apps and the
  Jellyfin-compatible API get only the effect, never the birthday or the
  limit.
- **Invitations** carry an age limit (a rating, an age or a birthday) and
  labels, so a child's limit grows with them from the start. A birthday
  limit going up
  on the first of the month, a few weeks early at most, is intended: the
  editor says so where the birthday is set.
- **Moving in from Plex** turns Plex's managed-user restrictions into an age
  limit (Plex's presets as plain ages)
  ([moving-in.md](moving-in.md#people-and-limits)).

## First start

- The first account is made in the web client with a setup code printed in
  the server's log, whatever address the request seems to come from (Docker,
  proxies and DNS rebinding can make the internet look local). The log
  gives it as a link to the setup page that fills it in
  (`http://localhost:2674/setup?code=…`, or the server's own address when it
  listens on just one; the port is the one it listens on, which Docker's or
  a proxy's may differ from). The page takes the code out of the address
  bar.
- 5 wrong codes in 15 minutes per address, 1,000 overall; a restart makes a
  new code. The code is 12 characters with no 0, O, 1 or I, written
  `XXXX-XXXX-XXXX`, and read in any case, with or without dashes. Setup
  checks the code on its own first (`POST /auth/setup/code`), which uses
  nothing up and counts a wrong code as setting up does.
- That account's main profile is the owner.

## Invitations

- An administrator makes an invitation: a link with a single-use code,
  lasting 7 days by default, with the new account's starting role and
  limits: libraries, an age limit (a rating, an age, or a birthday it
  grows with), and labels hidden and shown, so
  they apply from the first sign-in however long the invitation waits.
  The role is Member, or Administrator only when the owner makes the
  invitation.
- The person opens it, chooses a sign-in name and password, and lands in
  their main profile.
- Invitations can be listed and withdrawn. An administrator can share
  the link directly or send it by [email](#email-invitations). An administrator's
  invitation is withdrawn only by the owner, who alone makes them; the
  list offers no Withdraw on one to anyone else.
- An administrator can also make an account directly, with a password the
  person changes when they first sign in.
- The link holds a 16-character code (`/invite/XXXX-XXXX-XXXX-XXXX`),
  shown once when the invitation is made and kept only hashed. It lasts 1
  to 30 days; it can carry a note, and whether the account is home.
- The list shows each invitation as waiting, used, expired or withdrawn,
  with who made it and who it made. Withdrawing one keeps it in the list.
- Opening one is limited like setup codes: 5 wrong codes in 15 minutes per
  address, a public IPv6 one by its /64 (one home's, which it may rotate
  through; a local IPv6 address alone, and everyone whose address the
  server can't tell, on this computer or unknown, shares one count). A used, withdrawn or expired code says which
  (`invitation_gone`, with `details.gone` `used`, `expired` or
  `withdrawn`), and makes nothing.
- An invitation's limits are kept with it, and given to the new main
  profile in the same step that makes the account. An administrator's
  invitation carries none. Its labels are checked as a profile's limits
  check them (at most 50 in each list, each 1 to 255 characters) when it's
  made, so what's accepted is always within them. A rating Bosh no longer
  knows when it's accepted is kept, and holds the profile to works for all
  ages until the limit is chosen again.
- Limits kept that can't be read (an invitation made by another version)
  are listed as unreadable (`limits_unreadable`), never as limits that
  look real; such an invitation can be withdrawn, and accepting it is
  refused (`invitation_unreadable`).

### Email invitations

- **Optional delivery** (built). Only a confirmed administrator creating an
  invitation can request email. Check the same permissions, role and
  limits as for a copied link. Only the owner can invite an administrator.
  With no [mail server](integrations.md#mail-server), keep the existing
  link flow. With one, accept one optional recipient. Leaving it blank
  creates the link without sending. Notification preferences, channel
  availability and quiet hours have no effect on invitations.
- Store the original recipient privately while the invitation is waiting.
  Show it only to confirmed administrators authorized to manage that
  invitation. Delete it on use or withdrawal. Expiry hides it immediately.
  Clear expired recipients at startup and every minute. Never disclose the
  final account address to the inviter. Keep addresses and raw links
  out of logs, traces, analytics and audit details.
- On the emailed invitation link, prefill the optional [account email](#account-email)
  for password, provider and Tailscale joins. Let the recipient edit or
  clear it. Use a separate opaque reference for the email prefill, bound
  to this invitation and its lifetime. A copied invitation alone must not
  retrieve the recipient. Both paths consume the same single-use invitation.
  A forwarded email may expose its original recipient. Never put the address
  in a URL. Only the submitted value becomes pending. Verify it separately.
  After joining, the main profile manages the address in **Account → Email**.
  An invitation grants no proof of mailbox ownership or right to recovery.
- Create the invitation once, then attempt delivery. Preserve the link
  on failure, including when the server was disconnected in the meantime.
  Report mail server acceptance, refusal or a send limit separately from
  waiting, used, expired or withdrawn. Acceptance says nothing about
  delivery to the inbox. Where acceptance is uncertain, say so and
  offer Copy. Never retry automatically.
- On a definite failure, **Try again** uses the same recipient and link
  from the still-open page without extending expiry. Recheck the caller,
  original invitation and code, its waiting state and send limits on
  every attempt. Never accept an arbitrary link or email body from the
  client. On leaving the result, discard the raw link and the form draft. If another
  link is needed, withdraw the old invitation and create one.
- Use [Bosh's address](remote.md#one-address) for the link, or before it's
  set the address on this network. With neither, sending fails. For a home-only
  address, tell the administrator before sending that the recipient must
  be connected to the administrator's home network to accept the invitation.
  For private Tailscale addresses, explain the Tailscale requirement instead.
  Include the applicable access instructions in the email, addressed to
  the recipient. Omit both warnings for public addresses.
  Use the same destination in HTML and plain text. Include
  the server, inviter, expiry and single-use warning. Omit the private
  label, access limits and tracking. Following the link shows the existing
  join screen. Only completing account creation consumes it.

## Passwords

As Pley's:

- Hashed with Argon2id (19 MiB, two passes, one lane); at least 8
  characters and at most 256, not the sign-in name, not a common password.
- Sign-ins limited to 5 failures in 15 minutes per account from each
  address, and 50 from all addresses, so someone guessing elsewhere doesn't
  lock the owner out; and 20 failures in 15 minutes from one address
  whatever the name (a public IPv6 one by its /64), so one address can't
  try a password on every name or keep the hashing busy. Then every
  sign-in from it waits, the right password too; a wait answered says
  the longest of the limits holding it. That last limit counts only a
  client on the internet at its own address, straight or through a named
  proxy ([remote.md](remote.md#named-proxies)). Never a nearby address
  (this computer, a local network, a tailnet), where a proxy that isn't
  named, a container's port forwarding, a router's hairpin or a subnet
  router can put many behind one, so one person's failures would hold
  everyone; nor a named proxy's client it gives no address for. It's by the address alone:
  devices at home reaching the server at its global IPv6 address count
  by their /64 as any other on the internet, since on a hosted server
  strangers share that prefix. A peer on the internet is taken
  at its word whatever headers it sends, so sending them frees no one of
  it; a proxy on the internet that isn't named holds everyone behind it to
  the limit together, until it's named. A name longer than any account's (64 characters) or a
  password longer than any (256) is wrong at once, before it's counted or
  hashed, so the limits never hold a name of a megabyte.
- An unknown name costs as much to check as a real one, so names can't be
  found out by timing.
- Password checks queue, a few at a time, so a flood of sign-ins can't
  exhaust memory; a check that can't run answers busy and counts against no
  limit.
- **Changing the password** (with the current one, and a code where two-step
  is on) asks whether to sign out everywhere else: other sessions, app
  grants, Jellyfin tokens and app passwords. Checked by default, with a line
  saying why ("If someone else might know your old password, sign them
  out"); left unchecked, everything stays signed in. This session always
  stays.
- **A password set for someone else** (an administrator resetting it,
  `reset-password`) always signs out the account's other sessions, app
  grants, Jellyfin tokens and app passwords, since the person may have lost
  control of it. The account is marked to change it (`password_change_needed`
  in who is signed in), and so is an account an administrator makes
  directly. Until it's changed, the server refuses its sessions everything
  but who is signed in, changing the password, signing in and out,
  switching profile, the account and its profiles to pick from with their
  pictures, and what's public (`forbidden`, `details.reason`
  `password_change_needed`), and a Jellyfin app's sign-in with it fails;
  the web client asks for the new one at sign-in. A token of such an
  account (a Jellyfin app's, and app grants' once they come) opens nothing
  until it's changed, however it was made.
- **Tool tokens are never touched by a password change**, whatever API
  they're for: they don't come from the password, and ending them would
  break the tools that hold them. The password dialog lists the account's
  tool tokens, with when each was made and last used, and those made
  recently are marked, so one someone else made can be found and ended
  there.
- `bosh reset-password <name>` on the server's computer sets a new one,
  asked twice at the terminal or read from a file (`--password-file`),
  never from the command line: see [Getting back in](#getting-back-in).

## Getting back in

When nothing in the web client can help (the owner's password forgotten
away from home with password sign-in off behind a proxy, or two-step
sign-in with no app, passkey or recovery code left), whoever can run
commands on the server's computer can. Built (SEC3):

- **`bosh reset-password <name>`** sets the account's password, by the
  usual rules (8 to 256 characters, not the name, not a common one). The
  person running it chose it, so no change is asked for at the next
  sign-in. It ends the account's sessions, app grants, Jellyfin tokens,
  app passwords, Quick Connect approvals waiting for their app and
  sign-ins waiting for their second step, as a password
  an administrator sets does, and leaves two-step sign-in as it is (it
  says so, and names `reset-two-step`). While password sign-in is off, it
  says the owner's password signs in only at home, and another account's
  not at all.
- **`bosh reset-two-step <name>`** turns the account's two-step sign-in
  off: its app, its recovery codes and its passkeys all go, as passkeys go
  with an administrator's Turn off two-step (#683's taste call 14), since a
  lost phone usually holds both. It ends the account's sessions, app
  grants, Jellyfin tokens, app passwords, Quick Connect approvals and
  sign-ins waiting, since a lost device may still be signed in. While two-step is required, the
  account sets it up again at its next sign-in. An account with neither
  is told so, and nothing changes; so is one that would be left signing
  in only with a password while password sign-in is off, as an
  administrator's Turn off refuses it (it's linked to the provider, or
  password sign-in turned on, first).
- **Names** are matched as sign-in matches them (spaces around ignored, in
  any case). Both need the server stopped: they take the data folder's
  lock, as `bosh restore` does, put a restore waiting for the next start
  in place first (it would otherwise replace the change), and a database
  from an older version is started once first. Nothing more is asked:
  reading the data folder already means control of the server
  ([ops.md](ops.md#security)). Each says at the terminal what it changed;
  the server's log isn't written, as the server isn't running.

## PINs

- A profile may have a PIN of 4 to 6 digits, for switching to it and for
  approving a Quick Connect code for it.
- A PIN is set, changed or removed only by its own profile or by the
  account's main profile (and an administrator can remove one). The main
  profile is never asked for another profile's PIN, so a PIN on a child's
  profile can't lock a parent out.
- 5 wrong PINs in 15 minutes per profile; after 100 wrong in a row, the PIN
  stops working until it is set again.
- A PIN is never a way into an account from outside: it only works within a
  session or Quick Connect approval already signed in to the account.

## Passkeys

Built in SEC7, the owner having taken them on (2026-12-19); the design is
SEC2a's ([DESIGN.md](../DESIGN.md#signing-in-safely)). The library is
webauthn-rs, MPL-2.0, under an exception in `deny.toml`: its copyleft
reaches only its own files, and they're used unchanged
([overview.md](overview.md#rules-for-every-part)).

The web client signs in with passkeys (WebAuthn) as well as passwords:

- **Adding one**, in Account → Sign-in, takes the password, and the second
  step where two-step is on (a session that must set two-step up gave the
  password just now, so isn't asked again). Up to 10 an account, each
  named ("MacBook", "iPhone"; this browser and system, as Sessions name
  it, until the person names it), listed with when it was added and last
  used, renamed and removed. Renaming and removing ask nothing more: the
  session is the account's.
- **Signing in with a passkey** takes no name, password or code: the
  passkey is something the person has, unlocked by something they are or
  know, so it counts as both steps, and as confirming for administration.
  It signs in the account's main profile, then the profile picker shows.
  The sign-in page has a button for it, and its name field offers saved
  passkeys as it's focused (conditional mediation, `autocomplete="username
  webauthn"`). It works whether password sign-in is on or off, and
  whether two-step is on or not.
- **As the second step** after a password, in place of an authenticator
  code; and in place of one wherever the account confirms it's the person
  ([Two-step sign-in](#two-step-sign-in),
  [Confirming for administration](#confirming-for-administration)).
- **Where they work**: browsers allow passkeys only on a secure page at a
  domain name: HTTPS, not an IP address, or `http://localhost`. A passkey
  is bound to the name it was made at (the relying party's id), and works
  only there. So passkeys belong to one address the owner chooses, in
  Settings → Users → Sign-in; until one is chosen, none can be made.
  Choosing another stops those made at the old one: they're listed as made
  there, and can only be removed. An account whose only second step was
  passkeys signs in with a recovery code until it adds one again; with no
  recovery codes left (or none made yet), its two-step goes off, and while
  two-step is required it sets it up again at its next sign-in. An
  account left with only a password turns password sign-in back on, and
  a change that moves them and turns password sign-in off together is
  refused for those accounts (`password_only`). With
  the count of passkeys made at the chosen name beside it, the owner sees
  what moving costs.
- **Bosh's address is the default** (built in SEC5): setting it moves
  passkeys there, unless the owner chose another address for them than
  Bosh's (`passkeys_own_address`). Those that would stop working move only
  from the address before, which Settings asks about; an address [from the
  environment](remote.md#from-the-environment) never moves them. Before
  Bosh's address is set, the owner chooses the address Settings is open
  at, where passkeys can work there.
- **Opened elsewhere** (plain HTTP, an IP address, another name), the
  sign-in page's public options say where passkeys work and whether this
  page is it, and the web client says where to open Bosh instead of
  offering them. At the address [on this
  network](remote.md#one-address): "Passkeys need Bosh's address", with
  a link opening the same page there.
- The password stays, for Jellyfin's apps and for when no passkey is at
  hand; an account can't be passkey-only, and an account without a
  password (single sign-on) follows its provider and adds none.

How it's built:

- **Kept**: each passkey's public key, its signature counter and flags (as
  webauthn-rs records them), the name it was made at, its own name, when
  it was added and last used, and the session it last signed in. Nothing
  kept signs in by itself. Its credential id is unique across the server.
- **Challenges**: each waits in memory for one answer, at most 5 minutes,
  and is taken when answered, right or wrong; at most 1000 sign-in
  challenges wait, as anyone can ask for one, and at most 1000 others,
  so a flood of the first never pushes out the second. Past the 1000, the
  sign-in challenge that goes is the oldest of those asked from the
  network the most were (an IPv4 address, an IPv6 address by its /48, a
  site's), and between as many, the oldest of all: a flood pushes out its
  own first.
  Asking isn't limited by address, which would let anyone sharing one
  (behind a proxy that isn't named) keep everyone else's passkeys out. A restart, or choosing another address,
  drops them. A sign-in's challenge is named by an id given with it; the
  second step's is the waiting sign-in's; the rest are the session's.
- **Checks**: the answer's origin must be the chosen address exactly
  (scheme, name and port), its relying party id the chosen name, the user
  verified, and the signature the passkey's. An answer whose counter
  didn't go up, from a passkey that counts, may be from a copy of it and
  is refused. Refused answers say why (`passkey_refused`, with `gone`,
  `unknown` or `failed`, [api.md](api.md#errors)).
- **Adding** asks the browser for a discoverable credential (a resident
  key) with user verification, leaving out the account's own; the browser's
  answer comes from the session that asked. An account setting two-step up
  because it's required turns it on by adding one, with ten recovery
  codes.
- **Removing** the last working passkey of an account whose only second
  step is passkeys is refused (`last_second_step`): another second step is
  added first, or two-step turned off, so its recovery codes don't
  outlive it unseen. While password sign-in is off, removing the only
  way in besides the password is refused too (`only_way_in`). Removing
  never needs the address: one made at an old name can go anywhere.
- **Turned off by an administrator**: Turn off two-step leaves the
  account's passkeys, unless "Also remove their passkeys" is ticked
  ([Two-step sign-in](#two-step-sign-in)). While two-step is required
  they're removed too: kept, they'd meet it again, and nothing would
  change. While password sign-in is off, removing them is refused when
  it would leave the account with only its password (`only_way_in`); turning
  password sign-in back on is the owner's.

## Single sign-on

Built ahead of phase 1d at the owner's word: the identity layer and
OpenID Connect on the server, with their API, in SSO2 ([How it's
built](#how-its-built)), their web screens in SSO3, and Tailscale, server and
web, in SSO4. The design is SSO1's: the mockup's
`index.html#settings/users/sign-in`, `#account/sign-in` and `signin.html`'s
single sign-on states ([DESIGN.md](../DESIGN.md#single-sign-on)).

Decided by the owner (2026-12-16), and written into the rules below:
Tailscale is never an account's only way in, and never confirms
administration; the provider works at one saved address; administration
by a group lasts 4 hours from when it was given; Tailscale's app
capabilities aren't read for groups; and unlinking offers to sign out
the sessions that link signed in (SSO3).

People can sign in through an identity they already have: an OpenID
Connect provider, as most homelabs run (Authentik, Authelia, Keycloak,
Pocket ID, Zitadel, Kanidm and the like, and Tailscale's tsidp), and, in a
browser on the server's tailnet, their Tailscale user.

### The identity layer

Every way in besides a password feeds one layer, written once:

- **A provider** is a row with its kind and its settings. The kinds are
  `oidc` and `tailscale`; others may come, each as code in Bosh. There
  are no plugins.
- **A kind does two things only**: it starts a sign-in, and it returns a
  verified identity: the subject, a suggested name, the groups it's in,
  and whether a second factor was used. Anything it can't verify it
  doesn't return: an `oidc` provider's answer counts only once its ID
  token has passed every check below, and a `tailscale` one only once
  `whois` has named a person ([Tailscale](#tailscale)).
- **A link is (provider, subject)**, to one account. The subject is the
  provider's stable id for the person (OpenID Connect's `sub`, Tailscale's
  user id), never an email address or a name, so changing those at the
  provider takes nothing over. A subject links to one account at most,
  and an account has at most one link per provider. An identity links to
  an account; it never stands in for one.
- **Written once, for every kind**: linking (by an invitation, from
  Account → Sign-in, or automatically, for anyone or a group), groups to roles, the
  owner's password, sessions, confirming for administration, and the
  audit trail (each link, unlink, sign-in and refusal written to the log
  with the provider and the account, never the subject's secrets).
- **One provider of each kind in the settings**; the schema and the layer
  allow several, so a second needs no change to links or sessions.

### OpenID Connect

- **Set up by the owner**, in Settings → Users → Sign-in: the issuer
  address, a client id and secret (a secret of the server, kept with
  `secret.key`'s and never shown again; [ops.md](ops.md#keys)), the
  provider's name for its button ("Sign in with Authentik"), and this
  server's address, from which the redirect address
  (`…/api/v1/auth/sso/callback`) is made for the administrator to copy to
  the provider. Other administrators see it and can't change it: the
  provider decides who signs in as whom, and who is an administrator.
- **Check and save** fetches the issuer's discovery document first and
  saves only when it answers, over HTTPS (or HTTP on a private address),
  with the same issuer, a slash at its end aside: the provider's own is
  the one kept. The page then shows whether it's working,
  can't be reached, or turned down the client (from the last sign-in's
  answer), each with what to check; **Check again** asks it once more. Only the server's own calls to the
  provider say so: an `error` in the callback comes through the browser,
  which anyone can send, so it only refuses that sign-in. While it checks,
  the form's fields are read-only. Leaving the form stops the check, so
  nothing is saved, unless the server had saved it by then; either way
  the person stays where they went, and Settings shows what the server
  has.
- **Try a sign-in** goes through the provider as the administrator and
  shows what came back (the subject, name, groups, whether a second
  factor was used, and what that would mean here), so group names can be
  checked; it links, makes and signs in nothing.
- **The flow**: the authorization code flow with PKCE (`S256`), a `state`
  and a `nonce` of 128 random bits or more each, kept server-side with
  what the flow is for (signing in, linking, accepting an invitation,
  confirming) and bound to the browser that started it by a short-lived
  `HttpOnly` cookie; for linking and confirming also to the session and
  its account. The callback is refused unless all of them match, which
  stops one person's callback being finished in another's browser. A
  flow lasts 10 minutes and is used once. Sign-in through the provider
  always starts and ends at this server's saved address, so the cookie
  and the session land where the provider sends people back. Linking and
  confirming, which belong to a session, start only from a browser at
  that address; at another one (a LAN address, the tailnet's) the page
  says to open Bosh at the saved address instead of offering the button.
- **The ID token's checks**: its issuer (and the callback's `iss`, where
  the provider sends it) is exactly the one its discovery document names, its audience holds
  the client id (with `azp` the client id when there are others), its
  signature is by a key from the issuer's JWKS with an asymmetric
  algorithm (never `none`, nor a shared-secret one), it hasn't expired
  and wasn't issued in the future (a minute's leeway), and its nonce is
  the flow's. Groups come from the ID token, or from userinfo with the
  same `sub`.
- **Linking** in one of three ways:
  - **an invitation** accepted through the provider, in place of
    choosing a password: the person signs in there and comes back to
    choose a sign-in name (`preferred_username` suggested). An identity
    already linked to another account is refused, and the invitation
    stays usable; trying again asks the provider to show its sign-in
    (`prompt=login`), so another account can be chosen;
  - **from Account → Sign-in**, signed in already, after confirming it's
    them (the password, with the second step where two-step is on, or the
    provider again), by signing in through the provider once. An identity linked to another account is refused,
    and trying again asks the provider to show its sign-in;
  - **automatically**, at an identity's first sign-in, by the owner's
    choice of three:
    - **Nobody** (the default): only invitations and linking from
      Account → Sign-in.
    - **Anyone the provider signs in**: who reaches Bosh is then the
      provider's own access rules, so turning it on asks the owner to
      confirm that they limit it (a provider with open sign-up would give
      anyone an account), and while it's on, Settings → Users → Sign-in
      says so beside the provider.
    - **People in a group** the owner names.

    For anyone or a group, the account is a member with the starting limits the owner
    chose (libraries, an age limit, whether they live here), never an
    administrator (the administrators' group is separate). The sign-in
    name comes from `preferred_username`, made unique. An existing
    account is never linked by matching a name or an email. The choice
    gates making the account only: someone who leaves the group keeps
    their account until an administrator disables it, and the provider's
    own disabling of them stops their sign-ins through it.
- **Unlinking**: the person, from Account → Sign-in, after confirming
  it's them; or an administrator who manages the account, from its page
  (a lost device's Tailscale user, a provider account that's gone). The
  provider's link of an account without a password can't be unlinked
  until it has one; a Tailscale link always can, as Tailscale is never an
  account's only way in. Each session records the link it signed in
  through; Unlink offers, when there are any, to sign those out too
  (the person's own browser stays: the API's `sign_out`); left unticked,
  they stay until they sign out or are ended from the account's Sessions.
  Administration confirmed through any provider ends either way.
- **Refused**: an identity that isn't linked is told why on the sign-in
  page, with how to join, and nothing is made: with automatic accounts
  for nobody, that it isn't linked (open an invitation, or link it from
  Account → Sign-in); for a group, that it isn't in the group; for
  anyone, Bosh refuses nobody the provider signs in. Under every choice,
  a provider whose access rules say no, or a person who cancels there,
  comes back with `access_denied`: told the provider "didn't let you into
  this server", to try again or ask an administrator.
- **Administrators by group**, optionally: people in a group the owner
  names are administrators while they're in it. The group gives a grant
  that lasts 4 hours from the provider's last answer (a sign-in or
  confirming through it), not a stored role: when it lapses the account
  is a member, with the limits the owner chose for automatic accounts,
  until the provider says it's in the group again. For such an account,
  confirming is always through the provider and lasts 4 hours from when
  it was given, not from its last use; signing in with a password or
  passkey never counts as confirming or renews the grant; and its tool
  tokens with administration scopes work only while the grant does, and
  end when the provider says it has left. So leaving the group ends
  administration within 4 hours however the account signs in. The owner
  is never changed by a group, and a group never makes an owner.
- **Two-step**: a sign-in through the provider counts as two-step when
  its `amr` says a second factor was used; otherwise, where the account's
  own two-step is on, Bosh asks its second step after it (the callback
  goes to the sign-in page with `sso=two_step`). Where two-step is
  required and an account with a password has none, it sets it up next,
  as after a password sign-in.
- **Confirming for administration** through the provider asks it to sign
  the person in again (`prompt=login`, `max_age=0`), and counts only when
  the ID token's `auth_time` is within the last 5 minutes and its subject
  is the one linked to the session's account
  ([Confirming for administration](#confirming-for-administration)).
  A provider that sends no `auth_time` can't confirm.
- **Signing out** ends the server's session; signing out at the provider
  too is a setting (off by default), by its end-session address, with
  the ID token as the hint. A session keeps that token only while the
  setting is on, sealed with a key from `secret.key` and bound to the
  session ([ops.md](ops.md#keys)); confirming through the provider
  that signed the session in keeps its newer one. Turning the setting
  off, or the session's link going, drops it; a session without one
  (from while the setting was off, or whose token doesn't open) signs
  out there without a hint.
- **Changing the issuer** is another provider: it unlinks every account
  linked to the old one. The form says how many, names those it shuts out
  (the same ones as turning it off does, below), and asks first, once
  everything else about the form has been checked, so only when the change
  can be saved; the client secret is typed again for it. A new client id
  or secret keeps the links.
- **Turning it off** keeps the settings and the links: the button goes,
  and nobody signs in through it until it's on again. **Removing** the
  provider unlinks everyone. Either way, accounts with a password sign in
  with it, one with a passkey that works signs in with that, and a linked
  Tailscale user still signs in while [Tailscale](#tailscale) signs people
  in; the rest get a password from an administrator or `reset-password`,
  and both pages name them first.

### From the environment

`BOSH_OIDC_ISSUER`, `BOSH_OIDC_CLIENT_ID`, `BOSH_OIDC_CLIENT_SECRET` (or its
`_FILE`) and `BOSH_OIDC_NAME` set the OpenID Connect provider in place of
the one saved, as [every setting from the
environment](ops.md#settings-from-the-environment) is. All four or none.

- **Settings** shows the provider, tries a sign-in and checks it again.
  The API refuses to save another or remove it (409 `set_by_environment`).
  What the variables don't set stays the owner's to change there: whether
  it's on, automatic accounts, the administrators' group and signing out
  there too.
- **It starts and ends sign-ins at Bosh's address**
  ([remote.md](remote.md#one-address)), as that changes, whatever address
  was saved with the provider. Without one, it's the address saved for the
  same issuer, or the last Bosh had; with none of these the sign-in
  page has no button, and Settings says to set an address.
- **The issuer saved, or set before**, is the same provider: its links and
  choices are used. Only the name, client id and secret are the
  environment's, and Settings' own are back without the variables.
- **Another issuer** is another provider, with no links, and automatic
  accounts for nobody and no administrators' group, as those were chosen
  for the old one. No one is there to agree to unlinking anyone, so the
  old one's links are kept, unused: they sign nobody in, give no
  administration and aren't shown on accounts. Settings names the
  accounts that can't sign in for it (no password, no passkey that works
  and no link through another provider that signs people in now), with a
  provider set up or none. The links are used again when that provider
  is, from the variables, from Settings, or by taking the variables out.
- **Password sign-in** turns back on when an account is left with only its
  password, as when the provider is turned off, and stays on until the
  owner turns it off again.
- **Each provider has a row** (`in_use`, and `saved` for one Settings
  saved), as links need one. One only the environment has set
  holds its issuer, never its secret. Which is in use is settled at each
  start, before anyone signs in.
- **After a start** Bosh asks the provider, a few times over the first
  minutes while it doesn't answer, as both may be starting together. A
  provider that can't be reached never stops the start. Settings says so,
  or that the provider doesn't offer what a sign-in needs, which saving in
  Settings would have refused. How it answered is kept until the next
  start, which may bring another secret, and apart from how Settings' own
  did. A check doesn't use the secret, so one that passes doesn't clear
  that the client was turned down: a sign-in does.

### Tailscale

Built in SSO4, server and web. A browser on a device in the server's
tailnet can sign in as that device's Tailscale user, by asking the local
`tailscaled` who is connecting (its LocalAPI `whois`):

- **Browsers only**: the web client's sign-in, linking and accepting an
  invitation. Never Jellyfin's or Plex's APIs, app grants or tokens.
- **Straight over the tailnet only**: the TCP connection's own peer
  address is a Tailscale address (100.64.0.0/10 or fd7a:115c:a1e0::/48)
  arriving on the server's Tailscale interface, and nothing in front of
  it: never through Funnel, Serve or a reverse proxy, and never from a
  forwarded header. The request's `Host`
  must be one of the server's own tailnet names or addresses (its full
  MagicDNS name, its Tailscale addresses; never the name's first label,
  which a device's search domains resolve, so any DNS server it uses
  could rebind it), so a page that rebinds its own name to the server
  can't sign in through someone's browser.
- **No proxy on a tailnet device either**: a reverse proxy on an
  untagged device in the tailnet (a VPS publishing a domain, say) would
  arrive from a tailnet address with an allowed `Host`, and `whois` would
  name the proxy's owner for anyone on the internet. So the request's
  `Origin` must be the server's tailnet origin exactly, and
  `Sec-Fetch-Site` `same-origin` where the browser sends it; a request
  carrying `Forwarded`, `X-Forwarded-*`, `X-Real-IP` or `Via` is refused,
  as is a peer that is one of the named proxies or the server's own
  node. The same rules guard the read that shows "Continue as", so the
  name isn't shown through a proxy either. They hold for browsers, which
  send `Origin` and `Sec-Fetch-Site` as they are: a program that isn't
  a browser sends what it likes, so an untagged device that forwards
  traffic to Bosh without adding a proxy's headers (a TCP forwarder,
  nginx without `X-Forwarded-*`) signs whoever reaches it in as its
  user. Such a device must be tagged, as Tailscale advises for servers;
  Settings → Users → Sign-in's hint says so.
- **A person's device only**: a tagged device, a device shared in from
  another tailnet, and a device that routes others' traffic (a subnet
  router, an exit node or an app connector) never sign in, since `whois`
  would name the wrong person or none.
- **Linked by the Tailscale user's stable id**, never the login name,
  only from Account → Sign-in on such a browser after confirming it's
  them, or by accepting an invitation there. No automatic accounts and no
  groups: Tailscale's app capabilities aren't read for roles, which stay
  the provider's.
- **Never an account's only way in**: joining through Tailscale still
  chooses a sign-in name and password, and Tailscale doesn't count when
  deciding whether a link can be unlinked or a password removed. It names
  a device, which can be lost, shared or tagged later.
- **One click, never by itself**: the sign-in page offers "Continue as
  Simon" when the device's user is linked; nothing signs in until it's
  pressed (a `POST` with the web client's header). It doesn't count as
  two-step and never confirms administration: whoever is at a device
  signed in to Tailscale is who it names, so it proves the device, not the
  person.
- **Set up** in Settings → Users → Sign-in: the server reaches
  `tailscaled`'s socket (`/var/run/tailscale/tailscaled.sock`; in Docker
  its folder mounted into the container, as `tailscaled` makes the socket
  anew each time it starts, with the host's network or Tailscale in the
  container's network), shows its tailnet and address, and the owner
  turns sign-in on (off by default). The socket is found as Tailscale's
  own clients find it, or named by `tailscale_socket`
  ([ops.md](ops.md#configuration)).
- **Turned on for one tailnet**, the one Tailscale names when the owner
  turns it on. If the server's computer moves to another, the ids are
  another tailnet's users': nobody signs in, and Settings says so, until
  the owner turns it off and on again there, which removes every link. A
  name that appears or goes (an older `tailscaled` gives none) counts as a
  move.
- **A session it started records its link** (signing in, or joining with
  an invitation), so unlinking can sign it out, as for a lost phone.
- Tested against a stubbed `tailscaled` that answers `whois` as a person,
  a tagged device, a shared-in one, a subnet router, the server's own
  node and an unknown address, and with a proxied request through an
  untagged device (a tailnet `Host`, another `Origin`).

### Accounts without a password

- **A password is optional** for a linked account. One without a password
  signs in only through its links, and signs in to Jellyfin's apps with
  Quick Connect or an app password ([Apps and tools](#apps-and-tools)).
  It can set a password in Account → Sign-in after signing in again
  through the provider, and an administrator who manages it can set one
  from its page. Its provider link can't be unlinked while it has no
  password, and it can't be given ownership.
- **The owner keeps a password** whatever the providers do, and
  `bosh reset-password` stays the way back in, so a provider that's down
  or misconfigured never locks out the server.

### Password sign-in

Decided by the owner (2026-12-19); built on the server in SEC1, its
screens in SEC2b, to SEC2a's design. While a provider is set up, the owner can turn **password
sign-in** off (Settings → Users → Sign-in), so the provider's own second
step covers everyone:

- **What still signs in**: the provider, passkeys and Tailscale in the
  web client; Quick Connect and app passwords for Jellyfin's apps (an app
  password is long and random, so can't be guessed). The
  Jellyfin-compatible API's name-and-password sign-in takes only an app
  password: any other is refused, saying password sign-in is off and to
  use Quick Connect, without being checked, so the answer never says
  whether the account's password was right.
- **The owner's password** still signs in from the home network
  ([Sessions](#sessions)' `home_network`), so a provider that's down never
  locks the server out; `bosh reset-password` stays the way back in too.
- **Passwords are kept**, and can still be changed, for when it's on
  again. Confirming for administration takes the provider or a passkey
  (the owner's password too).
- **It can't be turned off** while any account, other than the owner's
  and disabled ones, signs in only with a password (no provider link,
  passkey or Tailscale link): the setting names them. Nor while the
  provider is turned off.
- **Turning the provider off, or removing it**, turns password sign-in
  back on.
- Sessions and tokens signed in by a password stay signed in when it's
  turned off.
- **Invitations** join through the provider only while it's off, making
  an account without a password ([Accounts without a
  password](#accounts-without-a-password)); joining with Tailscale, which
  chooses a password, isn't offered.
- **The sign-in page** learns it's off from the server's public sign-in
  options ([api.md](api.md#signing-in)), and then shows only the other
  ways in, with the owner's password offered on the home network.
- **Home** is a request from one of the server's own networks or a
  link-local address; in a container's bridge network, which can't see
  the home's, any private address outside the bridge. It's stricter than
  playing's home, as a proxy or tunnel that brings everyone from one
  address mustn't make them home. Not home:
  - an address that isn't known;
  - this computer's own (loopback among them), one on its bridges for
    containers and virtual machines, or in its container's own bridge;
  - a request through a proxy nobody named
    ([remote.md](remote.md#setting-it-up)), seen by the headers it adds;
  - an address on the home network that pages on HTTPS came from in the
    last 30 days with no forwarded header, or, for a named proxy's, neither
    `X-Forwarded-For` nor `Forwarded`: Bosh speaks plain HTTP itself, so a
    proxy is there. The browser says so, by `Sec-Fetch-Site: same-origin`
    from a page on HTTPS;
  - a client of a named proxy that such a page came from in the last day,
    whatever headers the request has: they may be the client's own;
  - a client of a named proxy, when the forwarded chain has another before
    it; when `Forwarded`, `X-Real-IP` or `CF-Connecting-IP` names another
    that isn't a named proxy, or one that can't be read; or when it's an
    address named as a proxy itself (one in a named network may be a
    device).

  **The addresses such pages came from** are the connections' own, never one
  a header names, and only a named proxy's or one on the home network. The
  latest 256 are kept, in the database too, so they last over a restart
  (their times to within the hour):

  - A page counts at once. What counts is in memory: signing in neither
    waits for the database nor reads it for this. An address is written, in
    the background, when it's new and when its time has moved by an hour.
    One that couldn't be written is tried again each minute.
  - They're read before the server answers its first request. If they can't
    be, no request counts as home until they can, tried again each minute,
    and the log says so, without an address.
  - Each minute those over 30 days old are cleared, and a time ahead of the
    clock (since set back), which counts as now, becomes now, so it ends
    too. Neither until the clock has run evenly for an hour, as it may be
    wrong until it's set.
  - They belong to the network the server is on, so they're
    [not in a backup](ops.md#backups): a restored server learns them again.

  Behind a proxy, the owner names it for this to work, or opens Bosh at its
  address on the home network. A proxy named, and set to send its clients'
  addresses, brings them home again a day after the last page without one.
  A device whose own address is kept (it runs the proxy, or did) counts as
  home again 30 days after the last such page. Nothing sooner clears it:
  another device at home, at Bosh's address there, still works. Away from
  home no password is checked at all while it's off; at home, any other
  account's right password is refused as off, a wrong one as wrong.
- **Accounts** can't be made with a password by an administrator while
  it's off, and a link that's an account's only way in besides its
  password can't be unlinked then. It's read as on whenever it couldn't
  be turned off now (no provider on, or an account with only a password),
  whatever is stored; turning the provider off or removing it stores it
  on.

### Not offered

- **Signing in by a header a proxy adds** (`Remote-User`, forward auth
  and the like), since it protects only a browser and can be forged by
  anyone reaching the server around the proxy (Tailscale Serve's identity
  headers included).
- **LDAP**, not now: Quick Connect and app passwords cover apps that ask
  for a password. If it's ever asked for, it would be only a password
  check for apps' sign-ins of accounts already linked, never a way to
  make or link accounts.

### How it's built

What the rules above leave open, as SSO2 built it:

- **The flow's secrets** (`state`, `nonce` and PKCE's verifier, 256
  random bits each) are kept in the server's memory, at most 1,000 at
  once: a restart mid-sign-in means starting again. The browser's cookie
  is `__Host-bosh_sso` on HTTPS (`bosh_sso` on HTTP): `HttpOnly`,
  `SameSite=Lax`, `Path=/`, for 10 minutes, a fresh one at each start;
  a flow at an HTTPS address reads only the `__Host-` cookie, which no
  other site on the domain can set. While an invitation waits for its
  sign-in name the cookie is set again, so it lasts as long as the wait
  (10 minutes from the callback, and from each name refused). A
  callback in another browser is refused, and its flow can't be used
  again. Sign-ins and invitations an address starts (a public IPv6
  address by its /64; a local one, a tailnet's, whole) are limited to 30
  in 10 minutes, counting only starts that asked the provider, so a
  flood from one can't push everyone's waiting flows out. Starts from
  this computer (a proxy or tunnel the server isn't told of) or from an
  address not known share 300 in 10 minutes, below the bound of 1,000
  flows. At that bound, the flow that goes is the soonest expiring of
  those started from the network the most were (an IPv4 address, an IPv6
  address by its /48, a site's), so a flood from one site's many
  addresses, each within its limit, pushes out its own first.
- **Starting**: signing in starts from a link the sign-in page follows
  (`GET /api/v1/auth/sso/start`), which goes to the saved address first
  when the page is at another; only a page the browser goes to starts
  one (`Sec-Fetch-Dest: document`, where the browser sends it), never a
  picture, frame or script another site loads, which would use up the
  starts of everyone at the visitor's address (`sso=refused`); every other purpose starts with a `POST`
  whose `Origin` must be the saved address's (`sso_wrong_address`, with
  the address to open). The callback sends the browser on to the page it
  started from, `sso` in its query saying how it went.
- **Signing in through the provider counts as confirming** only when its
  `auth_time` is within 5 minutes, as confirming through it does.
- **Administration by group** applies to an account's main profile, only
  while the provider is on: turning it off, or changing the group, ends
  every grant, and turning it back on doesn't bring them back before the
  provider answers again. A session such an account signed in with a
  password is never confirmed; the stored role stays a member's. While a
  grant lasts, the account is managed as an administrator's: by the owner
  alone, its sessions seen by the owner alone.
- **Automatic accounts' names**: `preferred_username` (or the name),
  cleaned to what a sign-in name may be, else `member`; taken, it's
  numbered (`ada2`, `ada3`).
- **Changing the issuer** keeps the provider's other choices; the links
  go. It needs the new issuer's client secret typed in: the old one is
  never sent to another issuer (`422`, with `details.fields.secret`).
- **Unlinking** a provider's link needs a password or another provider's
  link (a Tailscale one doesn't count).
- **Signing out there**: `POST /api/v1/auth/sign-out` answers where to go
  (`sign_out_at`) when it's on, with the provider sending the browser back
  to the sign-in page.
- **The ID token** is checked with ring: RSA (PKCS #1 and PSS), ECDSA
  P-256 and P-384, and Ed25519; optional claims of an unexpected type
  (`amr: null`, `groups` as an object) read as absent. The issuer's
  keys are kept an hour, and read again, at most every 30 seconds, for
  a token none of them fits or checks (a key rotated, under the same
  `kid` or none). Signing out waits 3 seconds at most to learn where
  to sign out at the provider; past that it signs out here only.
- **Tool tokens** aren't built yet; a group's grant works by the
  account's role as each request reads it, which they'll take.
- **Tailscale's provider** is a row of kind `tailscale`, made the first
  time the owner turns it on (with the tailnet's name Tailscale gave
  then); off keeps it and its links. It never makes accounts or reads a
  group: its identity (the subject, the user's id; the login, as the
  link's name) is handed to the layer by the API, which asks
  `tailscaled`, and the layer signs it in, links it or refuses it as for
  any kind. Its sessions are never confirmed and never two-step: where
  the account's two-step is on, the sign-in waits for its second step,
  as a password's does.
- **Straight over the tailnet**, as the API checks it before
  `tailscaled` is asked anything: the connection's peer is a Tailscale
  address, and the address it arrived at is one of the server's own
  Tailscale addresses (so a tailnet address put on the local network
  can't stand in); it came through no named proxy and carries no
  `Forwarded`, `X-Forwarded-*`, `X-Real-IP` or `Via`; its `Host` is the
  server's full MagicDNS name (none while the tailnet has MagicDNS off)
  or one of its Tailscale addresses; its `Origin` is
  `http://` and that `Host` exactly; and `Sec-Fetch-Site`, when sent, is
  `same-origin`. Every route that reads or acts on the device is a
  `POST` (what Tailscale says of the device too), since browsers send
  no `Origin` with a page's own `GET`s. An IPv4 peer on a dual-stack
  listener (`::ffff:100.x.y.z`) is asked about as its IPv4 address.
  `tailscaled` in userspace
  networking (Docker's image without a TUN device) hands connections on
  from this computer, so it can't sign anyone in: it needs the kernel's
  networking.
- **The LocalAPI** is found as Tailscale's own clients find it: on
  Linux and the BSDs `/var/run/tailscale/tailscaled.sock` (or
  `/run/…`, Synology's package's `/var/packages/Tailscale/var/…`
  and `…/etc/…` for DSM 6, QNAP's `/tmp/tailscale/…`); on macOS the
  open-source `tailscaled`'s `/var/run/tailscaled.socket`, else the
  standalone app's port and token in `/Library/Tailscale`; on Windows
  the service's named pipe. `tailscale_socket` names another. A device
  `tailscaled` doesn't know, and the server's own node (a proxy or
  tunnel on it), are as good as away: the page shows nothing.

### Testing

The identity layer is tested against a kind of the tests' own (the
accounts crate's tests): each way of linking, automatic accounts for
nobody, anyone and a group (each refusal, a name already taken made
unique, never an administrator, never linked by name or email), the
group's grant, confirming through the provider, unlinking with and
without signing out its sessions, and accounts without a password.
OpenID Connect is tested against a provider of the tests' own (every
check of the ID token, keys read again, userinfo's groups), and in CI
against Authelia and Authentik run in Docker
(`crates/oidc/tests/providers/run.sh`, which needs Docker): signing in,
and signing in again for confirming. An account with no password
approves Quick Connect for its apps. tsidp is tested for signing in
and linking; Tailscale marks it experimental, so the docs promise no more
than it does. Not in CI yet: tsidp signs people in by asking
`tailscaled` who they are, so it needs a tailnet to run on, which CI
doesn't have. Tailscale sign-in is tested against the stubbed
`tailscaled` above (`crates/tailscale`'s stub, through the API's
tests).

## Two-step sign-in

Built on the server (SEC1); the web client's screens are SEC2b's, and
passkeys SEC7's. The design is SEC2a's
([DESIGN.md](../DESIGN.md#signing-in-safely)).

As Pley's:

- Optional, unless the owner or an administrator requires it of everyone.
- **Second steps**: an authenticator app's codes (TOTP), the account's
  passkeys ([Passkeys](#passkeys)), and ten recovery codes, each used once.
  While two-step is on, any of them follows the password.
- **Turning it on** takes the password and a first code from the app, or,
  for an account that already has passkeys, the password and a passkey;
  either way it ends with ten recovery codes. Passkeys work only at the
  name they belong to ([Passkeys](#passkeys)); one made at a name they
  no longer belong to stops working, and isn't a second step. **Off** takes the password
  and a second step; the recovery codes stop working, and passkeys still
  sign in by themselves. **Moving to another app** takes the password and
  the current second step (a recovery code, once the app has stopped),
  then a first code from the new app; the old app's codes stop then.
- **Recovery codes** are shown once, to copy or print, never as a file
  ([web.md](web.md)); making new ones (with the password and a second
  step) ends the old ones. The web client warns at two or fewer left.
- 5 wrong codes in 15 minutes per account; after 100 in a row, the app's
  codes stop and only a recovery code (or a passkey) signs in. Since that
  follows the right password 100 times, the web client says someone may
  know the password and offers changing it, then setting up the app
  again.
- Authenticator secrets are encrypted with `secret.key`
  ([ops.md](ops.md#keys)); recovery codes
  are stored hashed.
- **Required of everyone**: only an administrator who uses it can turn it
  on. Before confirming, they see who will be signed out and how many
  accounts will start using passkeys as their second step.
  Accounts without a second step are signed out everywhere (their
  sessions, app grants, Jellyfin tokens and app passwords) and set it up
  at their next sign-in, after the password and before anything else,
  with an app or a passkey. An account with passkeys meets it already:
  its two-step turns on with its passkeys as the second step, and it
  isn't signed out; it's shown its ten recovery codes at its next sign-in
  (at once, for the administrator turning it on). It can't be turned off while required,
  only moved to another app, and an account's last passkey can't be
  removed while it's the account's only second step. Accounts without a
  password (single sign-on) follow the provider's own second step.
- **Turned off by an administrator**: for someone who has lost their
  recovery codes and access to their app or passkeys, whoever can set
  the account's password can turn its two-step off. That signs the account out everywhere, and
  can remove its passkeys too.
- **Offered firmly, never forced** (decided by the owner, 2026-12-19):
  while Bosh's address is set ([remote.md](remote.md#being-on-the-internet)),
  an administrator without two-step is asked to turn it on when the
  address is saved and at each of their sign-ins, with Not now.
- Jellyfin's apps can't ask for a code, so accounts with two-step sign-in
  use them through Quick Connect ([jellyfin.md](jellyfin.md#quick-connect))
  or an app password.

How it's built:

- **Codes**: RFC 6238 as every authenticator app reads it (HMAC-SHA1, 6
  digits, 30-second steps), taken a step early or late for clocks that
  drift. A code works once: the step of the last one taken is kept, so a
  code seen over someone's shoulder can't be used again. The secret is
  160 random bits, shown as base32 and as an `otpauth://` address (what
  the QR code says; the web client draws it).
- **Recovery codes**: 16 characters of Crockford's base32 (80 random bits),
  shown as four groups; typed in any case, with or without dashes and
  spaces, `I`, `L` and `O` read as `1`, `1` and `0`. Each is kept as a
  SHA-256 hash bound to its account, so recovery codes still sign in when
  `secret.key` is lost (the app's codes don't: they need the app set up
  again).
- **Signing in in two steps**: the right password (or a provider's
  sign-in without its own second factor, or Tailscale's) gives a ticket
  rather than a session, in an `HttpOnly` cookie of its own; the sign-in
  waits 10 minutes in memory, and the second step turns it into a session
  as the password would have started it ([api.md](api.md#signing-in)).
  A restart means signing in again, and so does anything that ends the
  account's sessions (a password set, signing out everywhere, disabling)
  or its two-step. A ticket is claimed while its code is checked, so two
  requests with it use one code at most. The code is used up in the same
  write as the session, after checking the sign-in can still start, so
  nothing that stops it (a password set, its sessions or two-step ended)
  leaves a recovery code spent. The wrong-code limit is the
  account's, whichever sign-in the codes come to; an app's code used
  already isn't counted as wrong.
- **What a waiting sign-in keeps**: where a provider's sign-in was going
  (its return path), given back with the second step's answer, so it goes
  on there; and the password it was given with, so a password set while it
  waits ends it. A password sign-in with two-step off checks the password
  again as its session is written, for the same reason.
- **Setting the app up**: a secret is shown and waits 15 minutes, for the
  session that asked alone, until a code from the app turns two-step on
  (with ten recovery codes) or moves it to that app. Five wrong first
  codes drop it. Turning it on asks for the password with the first code
  (the secret's answer says whether, `password_needed`), unless the
  session signed in with the password within the last 10 minutes or must
  set it up before anything else; a provider's or Tailscale's session
  always gives it. An account without a password can't set it up:
  its provider's second step applies.
- **What asks for the second step**, where two-step is on, with the
  password: confirming for administration, changing the password, handing
  over ownership, new recovery codes, moving to another app and turning it
  off. Changing the password from a Jellyfin app is refused.
- **Required of everyone**, a session whose account must set it up reaches
  only who it is, signing in and out, its account and profiles, and
  setting the app up: everything else answers `forbidden`
  (`two_step_setup_needed`), after any password change an administrator
  asked for. Those signed out by it are told why at their sign-in page
  (`two_step_required`).
- **Offered firmly**: who is signed in carries `two_step_offer`, true for
  an administrator without a second step while Bosh's address puts the
  sign-in on the internet
  ([remote.md](remote.md#being-on-the-internet)). An administrator whose
  account has no password isn't offered it, as they can't set it up.
- `bosh reset-two-step` turns an account's two-step off from the
  server's computer, its passkeys with it ([Getting back in](#getting-back-in)).

## Sessions

The web client's sign-ins:

- A separate random 128-bit cookie (`__Host-bosh_browser` on HTTPS,
  `bosh_browser` on HTTP) lasts 400 days from sign-in, longer than any
  session, and survives sign-out.
  It uses the session cookie’s protections and grants no access. Only
  [new sign-in notices](notifications.md#security-notifications) use it.
  The server keeps a hash per account and the last use. Clearing cookies
  makes the next sign-in look new. The browser an account is made on is
  known from the start.

- A session token is 256 random bits, stored hashed, kept in an
  `HttpOnly`, `SameSite=Lax` cookie no script can read
  ([api.md](api.md#signing-in)). When the page is on HTTPS the cookie is
  `__Host-bosh_session`, `Secure`: a browser takes a `__Host-` cookie only
  from a secure page, for the whole site, so no other name under the
  domain (nor anyone on the network, over plain HTTP) can set or shadow
  it. Over plain HTTP, which a server on the local network often is, it's
  `bosh_session`, without `Secure` (browsers drop a `Secure` cookie, and
  refuse a `__Host-` one, there). A request carrying both is taken by the
  `__Host-` one. A plain one from a page on HTTPS, as sessions were kept
  before the prefix, still signs in, so nobody was signed out by the
  change; a sign-in on HTTPS clears it, and signing out there clears
  both. The two-step cookie is named the same way.
- **Signing out** ends the session in each cookie it clears. One already
  gone, or one that can't be ended, stops neither the others ending nor the
  cookies being cleared: the browser is signed out, and one that can't be
  ended stays in its account's Sessions. The answer waits 2 seconds at most
  for them, as a new sign-in's does. Where the browser goes to sign out at the
  provider is asked of the session the page uses, then of the other's.
- A session lasts 30 days from its last use, and a year at most.
- **A new sign-in in a browser ends the one it replaces**, as signing out
  does, with [what it plays](#what-ends-with-a-sign-in), its event streams and
  its push subscriptions. That's every way of signing a browser in:
  a password, a passkey, the provider, Tailscale, their second step, and an
  invitation accepted. The one it replaces is the session in the cookie the
  new one's is written over, never one named another way; a request that
  isn't taken by its cookie (one with an `Authorization` header) ends none.
  The provider that signed it in isn't signed out: the person has just
  signed in, perhaps through it.
  - It ends once the new sign-in is made. One that's refused, or waits for its
    second step, ends nothing. The answer waits for it 2 seconds at most:
    with the database busy, it ends a little after. If the session before
    can't be ended, the new sign-in stands and the other stays in its
    account's Sessions.
  - When the same account signs in again, its profiles' push subscriptions in
    that browser go on with the new session. When it's another account, the
    browser asks about notifications again and removes the downloads kept
    there ([web.md](web.md#offline-downloads)).
  - The browser's other tabs are told a second later, with the new cookie in
    the browser by then: they find who's signed in now. What they play stops,
    the same account's too. A tab that asks while the answer is still on its
    way goes to the sign-in page, and a browser the answer never reaches signs
    in again.
  - Switching profile, confirming, linking and trying a provider's sign-in
    keep the session they're made in.
- Each session is one device: its browser and system, its address,
  whether it signed in at home (`home_network`, as
  [playback](playback.md#automatic) tells it), and
  where it was first and last used. The person sees and ends their
  sessions in the web client (from the account's main profile);
  administrators see and end members' accounts' sessions. A use is
  written beside its request, and counts, and shows wherever last use
  does, before it's written; clearing out sign-ins past their time, at
  each new one, writes the uses waiting first. The owner's and
  administrators' accounts' sessions are the owner's alone to see and
  end, and so are their play sessions and plays in Activity
  ([web.md](web.md#activity)): to any other administrator they answer as not there, and their
  accounts show no last use (`last_seen`), nor how many of their profiles
  are watching now (`watching`, a count, never what; Activity's
  machine-wide numbers can still show that others are playing, as
  [web.md](web.md#activity) says). An
  administrator sees their own account's from its main profile, as anyone
  does.
- A session that ends, whose account is disabled, or that a password change
  signs out, stops working at once, even one being checked at that moment.
  Its event stream and remote connection close at once too, and
  [what it plays ends with it](#what-ends-with-a-sign-in). While
  the sign-in can't be checked (the database not answering) they stay
  open, for 5 minutes at most; then they close as if it had ended.
- A restore signs everyone out ([ops.md](ops.md#restoring)). The server
  notes the sessions it ends (their tokens' hashes, as sessions keep
  them, until they'd have ended anyway), so a request with one answers
  `unauthorized` with `details.reason` `server_restored`, and the sign-in
  page can say the server was restored.

## Appearance

How Bosh looks is partly the profile's and partly the screen's:

- **The profile's**: a **theme** (`bosh`, `tide`, `plum`, `cocoa` or
  `slate`), a **font set** (`bosh`, `plain`, `clear` or `marquee`) and a
  **text size** (`standard` or `larger`, 15% larger, with any font set), kept on the
  server with the profile, so they follow it to every browser, phone and
  TV, and each person in a household has their own. They start as `bosh`,
  `bosh` and `standard`. The lists are the server's, fixed for a version; what each
  looks like is the client's ([DESIGN.md](../DESIGN.md#themes)).
- **The screen's**: light, dark or the system's, kept by each browser or
  app, never on the server: the same person wants dark on the TV at night
  and light on a laptop at noon.
- **Who sets them**: only the profile itself, as an everyday setting (no
  PIN, no password), Kids profiles too. The account's main profile can't
  set another profile's, or lock them, as it can its limits: they protect
  no one, and the person looking at the screen knows best what they can
  read. The server refuses a `PATCH` of them from any other profile's
  session. An administrator never sets them either.
- **The API, in words**: `/api/v1/me` answers with the profile's
  `appearance`, an object with `theme`, `fonts` and `size`, each a name
  from the lists above. A `PATCH` of the profile, from its own session, names only
  what changes, `{ "appearance": { "theme": "tide" } }`,
  and answers with the whole `appearance`; a name not in the list is
  refused with the usual error, naming the field. A client may give the
  choice's place among its page's, `order`: the page's own id (new each
  time it loads) and a number, larger for each later choice. A part a
  later choice of the same page's set already is let be, so the last
  choice wins however the requests arrive (one sent as a tab closes can
  overtake one still on its way); a refused change counts for nothing.
  The order holds within one page: two pages, or a page and the one
  loaded after it, are taken as their changes come.
  The change goes out on
  the event stream as the profile's, so the profile's other open browsers
  redraw. Jellyfin's apps never see it.
- **Unknown names**: a client that doesn't know a name (an older client,
  a newer server) draws Bosh's; it never refuses to draw.
- **Moving in**: nothing comes from Plex or Jellyfin; every profile starts
  at `bosh`.

## Switching profile

Within a session, the person can switch to another profile of the same
account:

- To a profile that can see or do **no more** than the current one: no PIN
  needed.
- To a profile that can see or do **more** (an administrator, a higher age
  limit, other libraries, fewer hidden labels, Live TV where the current one
  has none, downloads, more streams, conversion): its PIN, if it has one.
  Without one, the switch asks nothing. Each profile's limits count as
  they apply, within its main profile's; when that can't be told, the PIN
  is asked.
- From the account's **main profile**: never a PIN.
- To the account's **main profile**: its PIN, if it has one, since it looks
  after the others (their PINs, sessions and profiles).
- So an administrator profile without a PIN opens from the account's other
  profiles, to watch as it (its libraries, no age limit, its history and
  My List); a household that doesn't want that sets a PIN on it. Its
  administration still asks for the password
  ([Confirming for administration](#confirming-for-administration)).
- The profile picker ("Who's watching?") shows the account's profiles at
  sign-in and whenever the person asks.
- **What plays stops** once the switch is made: the film's place is kept
  for the profile that watched it (the switch carries its stop), and a
  channel the profile before watched on the device the switch names
  (`device`) is stopped on purpose, its connection free at once. A switch
  that's refused (a wrong PIN) stops nothing.
- **Downloads being removed** with Undo still offered are canceled once
  the switch is made, as the profile before (`removed`, their ids, and
  `canceled`, those canceled on their way, which stay if they've reached
  their device since): only those it could cancel itself, and any it couldn't are left alone without
  failing the switch. A switch that's refused cancels none.
- **It's the session's switch**, so every tab of the browser is on the new
  profile. What another tab had begun for the one before is refused
  ([api.md](api.md#the-profile-a-request-is-for)).

Apps that switch profiles (the native apps, later) follow the same rules,
with the `profiles` scope. A Jellyfin token never switches: each profile is
its own Jellyfin user ([jellyfin.md](jellyfin.md#profiles-and-users)).

## Confirming for administration

Administration (server settings, libraries, accounts and invitations,
connections, Live TV's setup, backups, everyone's activity: every route
with `admin` or `admin_session` access, [api.md](api.md#scopes), and an
administrator reaching another profile's playback queue,
[playback.md](playback.md#the-queue), or another account's: its profiles,
their [limits](#limits) and what they see, its passkeys) needs
the account's identity confirmed recently, not only its profile:

- **Confirming**: the account's password, and a code where two-step sign-in
  is on, one of its passkeys, or signing in again through the single sign-on
  provider ([Single sign-on](#openid-connect)). A PIN never confirms: it
  only switches profiles, and others in the household may know it. Nor
  does Tailscale: it names the device, not the person at it
  ([Tailscale](#tailscale)).
- **For 4 hours** from the last use of administration in that session
  (from when it was given, for an administrator by a provider's group;
  [OpenID Connect](#openid-connect)), then it asks again: long enough for an evening's setting up without
  being asked twice, short enough that a laptop left signed in doesn't
  stay open to Settings for days. Signing in with the password or a passkey counts as
  confirming, so an administrator who just signed in isn't asked twice
  (not for an administrator by a provider's group, who confirms through
  the provider). A use within a minute of the last is confirmed without
  writing it. What a page left open, or the top bar, asks again by
  itself (Activity, the accounts, a profile's limits and what it sees, a
  log being followed, a move or a
  backup under way, a proxy to trust) needs
  administration confirmed but isn't using it, so an open page doesn't
  keep it confirmed. The same reads don't count when the page first makes
  them, as the server can't tell those apart.
- **Ends early** when the session switches to another profile and back,
  or when the account's password changes.
- **Only administration the person is doing asks**: a change (Scan, Add
  library, any setting saved), or what an administration page (Settings,
  Activity, setting up) or the person asks to see. Viewing everything else
  never asks: Home, the libraries, titles, My List, Live TV's guide,
  Recordings and the player read nothing that's administration, and a
  read a page makes by itself elsewhere, refused for confirming, is left
  unanswered rather than asking (the web client;
  [web.md](web.md#administration)). Canceled, the page's own reads don't
  ask again until the person does something there or opens another page.
- **Notification availability** follows the active profile's role.
  Only the main profile can use [account email](#account-email).
- **Everyday settings never ask**: the profile's own (language, tracks,
  theme, fonts and text size, notifications, library order), and the account's own pages, which ask
  for the password where they always do (changing it, two-step, passkeys).
- **Apps** that switch to an administrator's profile (the native apps,
  later) confirm the same way before a token with the `server` scope opens
  anything; a token approved by the administrator's profile itself was
  confirmed when it was approved.
- Wrong passwords here count toward the account's sign-in limits
  ([Passwords](#passwords)).

## Apps and tools

Jellyfin tokens and app passwords are built. App grants and tool tokens are planned.

| Kind | Made by | Used with | Lasts |
|---|---|---|---|
| **App grant** | OAuth 2.1 with PKCE, through the web client's consent page; TVs with a device code | The server's own API: native apps (later), apps by others | Access tokens 1 hour; refresh tokens rotate on use; the grant ends 90 days after last use |
| **Jellyfin token** | Name and password, or Quick Connect, in a Jellyfin app | The Jellyfin-compatible API only | Until ended, or 180 days after last use |
| **Tool token** | An administrator, in the web client (Apps and devices → New token), choosing its scopes and API | The server's own API, the Jellyfin-compatible API or the Plex-compatible API ([plex.md](plex.md#tokens)), as chosen | Until ended, or a date set when made |
| **App password** | Anyone, for their own profile, in the web client (Apps and devices → New app password), named for the app ("Home Assistant") | Used by an app or tool with the Jellyfin-compatible name-and-password sign-in to obtain a Jellyfin token for one profile | Until ended |

- Every token is for one profile, has scopes, is stored hashed, and is
  listed in [Apps and devices](#apps-and-devices).
- **Tool tokens are made only by administrators**, for their own profile,
  and shown once. A tool token can be limited to addresses (an IP address
  or a network, as Pley's tokens can); a request from elsewhere answers
  `401`. Tools that need someone else's data (a sync tool for a
  member's watch state) aren't offered to members; such a member uses a
  Jellyfin-compatible tool that signs in as them.
- **App passwords** are for apps that can't do Quick Connect or take a
  token: 24 random characters in groups, shown once, stored hashed. One
  works only in the Jellyfin-compatible API's name-and-password sign-in,
  for the profile it was made for, and stands in for the password and
  two-step sign-in together, so it is made only by someone fully signed in.
  Ending it ends the tokens it signed in to. At most 25 per profile;
  wrong ones count against the same attempt limits as passwords.
  It's typed with the account's sign-in name, any case and with or
  without its dashes, and is kept as a SHA-256 hash (it's 120 random
  bits, so a slow hash adds nothing); it works nowhere else, not in the
  web client's sign-in nor where the password is asked again. Signing in
  again with it from the same device (its `DeviceId`; for an app that
  sends none, the same app and device names from the same address, but
  never at `100::`, where a named proxy that gives no address puts all its
  clients, [remote.md](remote.md#named-proxies); there an app that signs
  in at each start keeps a sign-in each time, until they go idle or pass
  the most a profile holds) ends
  that device's earlier token, as Jellyfin keeps one sign-in for each
  device, so an app that signs in at each start (Home Assistant) doesn't
  fill the list.
  App passwords are kept in backups, as passwords are; the tokens they
  signed in to aren't ([ops.md](ops.md#backups)).
- [Jellyfin display preferences](jellyfin.md#settings-apps-save) belong to
  the profile, as do its separate [Moonbase settings](jellyfin.md#moonbase-settings).
  Signing out leaves them in place for the next sign-in.
  Deleting the profile deletes them.
- A token never gains scopes: not by being refreshed, not when its profile
  becomes an administrator's.
- "Sign out everywhere", a password change with that box checked, a password
  set by an administrator or `reset-password`, and requiring two-step of an
  account without it end the account's sessions, app grants, Jellyfin
  tokens and app passwords.
- Tool tokens end one by one in Apps and devices, on the date set when they
  were made, or when their profile stops being an administrator, the
  account is disabled, or it is deleted.
- A profile holds at most 100 tokens of each kind; past that, the least
  recently used ends.
- Tokens of one API open nothing on another: a Jellyfin token on
  `/api/v1` answers `401`, saying which API it's for.

## Scopes

| Scope | Allows | Given to |
|---|---|---|
| `library` | See the profile's libraries, works, collections, history | Any |
| `play` | Play, and keep the profile's progress, watched marks, ratings, track choices | Any |
| `lists` | Change My List and the profile's playlists | Any |
| `live` | Watch Live TV, and record where the profile may | Any |
| `requests` | Request titles and follow the profile's requests (phase 7) | Any |
| `remote` | List and control the account's players, and cast to the household's devices (home accounts; [casting.md](casting.md)) | Any |
| `profiles` | Switch to the account's other profiles, by the rules above | The server's own native apps |
| `activity` | See what everyone is playing, and the server's health and metrics (administrators' profiles), or the profile's own playback (others) | Tools; the server's own apps |
| `manage` | Edit metadata, artwork and collections, and stop playback sessions (administrators' profiles) | Tools |
| `server` | Administer libraries, accounts, invitations and the dashboard (administrators' profiles) | The server's own native apps, never with a TV's device code |

Jellyfin tokens from apps always have `library`, `play`, `lists`, `live`
and `remote`; `manage` and `activity` only on tool tokens made for the
Jellyfin-compatible API.

**Never through a token**, whatever its scopes, only in the web client's own
session:

- the account's own sign-in name (changing it; the Jellyfin-compatible
  API gives the main profile's as its user's `Name`, as Jellyfin gives a
  username: [jellyfin.md](jellyfin.md#profiles-and-users)), password,
  PINs, two-step sign-in, sessions and tokens;
- the owner's and administrators' roles;
- anything that holds the server's secrets: its settings, connections'
  settings and secrets, pairings and sharing, the transcoder's settings,
  backups.

No answer to a token carries a secret, a server path or another profile's
data, with these exceptions for administrators' tokens. A Jellyfin
app token can read and change [item data](jellyfin.md#watch-state)
for another profile by id, within that profile's limits. A Plex `manage` tool
token sees files' paths, for Kometa's asset folders
([plex.md](plex.md#kometa)), and a Jellyfin tool token with `activity`
lists every profile as a user, by id, name and picture only, for tools that
import users
([jellyfin.md](jellyfin.md#profiles-and-users)). Neither is built yet: there
are no tool tokens, and a Jellyfin token's `/Users` lists only its own
profile, an administrator's included.

## Quick Connect approval

The web client's side of Jellyfin's Quick Connect
([jellyfin.md](jellyfin.md#quick-connect)):

- `POST /api/v1/quick-connect/lookup` with a code (session only) answers the
  waiting device: app and version, device name, the address and its place
  (the home network, a private network or a country;
  [ops.md](ops.md#places-for-addresses)), when it asked and when the code
  ends. A code
  not waiting answers `404` `code_not_waiting`.
- `POST /api/v1/quick-connect/approve` with the request looked up (its
  `id`, so a code that ended and was given to another app meanwhile isn't
  approved by mistake), the code and a profile of the
  account (and that profile's PIN, by [Switching profile](#switching-profile)'s
  rules from the session's profile) approves it; the device then gets a
  Jellyfin token for that profile, marked as made by Quick Connect and
  approved by the session's profile. Any profile approves, for any of the
  account's profiles. Confirming for administration doesn't apply.
  An administrator's token can change another profile's item data.
- `POST /api/v1/quick-connect/undo` with the request approved (its `id`)
  undoes the approval, straight after it: not used yet (nor ended), the
  app never signs in with it; used, within 10 minutes of signing in, the app it
  signed in ends (its token has the request's id), and later it's ended
  in Apps and devices, by its rules. Only the profile that approved it,
  or the account's main profile, undoes it; anything else answers `404`
  (`quickConnect.nothingToUndo`).
- Signing out everywhere, or a password change that signs out elsewhere,
  ends codes approved and not used yet too.
- 10 wrong codes in a minute per account locks lookups and approvals for
  10 minutes: `429` `quick_connect_locked`, with `Retry-After`.
- Turned off, both answer `403` `quick_connect_off`.
- Only a web client session approves: no token, of any scope.
- `GET`/`PATCH /api/v1/other-apps/settings` (administrators) turn Quick
  Connect on or off.

## Apps and devices

One page in the web client lists, for the person's account:

- sessions (browsers), with device, address, place
  ([ops.md](ops.md#places-for-addresses)), first and last use;
- app grants, Jellyfin tokens, app passwords and tool tokens, each with its
  app, device, profile, scopes, who approved it, first and last use;
- each can be ended, and "Sign out everywhere" ends all but this session
  and the tool tokens.

The account's main profile sees and ends all of the account's; another
profile sees and ends its own Jellyfin tokens and app passwords (and makes
its own app passwords), and nothing of the others'. Built so far
(`/api/v1/account/apps`, session only): Jellyfin tokens, with how each
signed in (the password, Quick Connect and which profile approved it, or
which app password), and app passwords, with how many apps each has
signed in now; app grants and tool tokens join as they come. Sessions
stay on their own page, the main profile's. An app ended here, or
however its sign-in ends, is refused whatever it asks next, and one
holding Jellyfin's `/socket` open stops being a remote-control target at
once: the socket checks its token again as the sign-in ends.

The page also names this browser: its one name, kept in its record among
the account's devices ([playback.md](playback.md#an-accounts-devices); 1
to 40 characters, empty for its own), which the cast menu, the Downloads
page, Activity and the queue all show
([web.md](web.md#casting-and-remote-control)). Any of the account's
profiles names the browser it's using (`PATCH /api/v1/devices/{id}`, by
the browser's own device id); the Downloads page's Rename on This device
edits the same name. A named browser is kept a year unseen, as the
account's other devices are (a browser whose storage was cleared has a
new id, and its old name is left with the old record).

Administrators see members' accounts' in the account's settings, and end
them there; the owner's and administrators' accounts' are the owner's
alone ([Sessions](#sessions)).

## What ends with a sign-in

What a device plays ends when it's signed out, however that comes about:
signing out there, a new sign-in replacing it in its browser, ending it from
Sessions or Apps and devices, signing out everywhere, a password change that
signs others out, unlinking a provider's sign-in with its sessions, an app
password ended, and an account disabled or deleted, or a profile deleted.

- **Everything it plays, at once**: films and episodes, converted or sent as
  a file, downloads being sent, and Live TV, whose tuner is free for another
  channel when nobody else watches it. A file cut off so ends in an error, never
  as if it were complete, and a download's key opens nothing from then on.
- **By the sign-in, not the profile**: the account's other devices, and
  others watching the same channel, play on, and a recording under way isn't
  touched. Tabs of one browser share its sign-in, so signing out in one ends
  all of them.
- **A sign-in that goes on** ends nothing: switching profiles, a session used
  again, and an app that signs in again with its app password: its sign-in
  goes on by a new token, which it asks with from then on.
- **One signal** tells of every such end once it's saved
  (`Accounts::sign_ins_ended`); one follower then asks which of the sign-ins
  something plays for are over, and ends that. What starts at the same
  moment is checked too, and everything playing every 30 seconds. Sign-ins
  that can't be read leave things playing and are asked about again after 5
  seconds.
- Casts have [their own rule](casting.md#who-may-cast).

## Disabling and deleting

- An administrator can **disable** an account (not the owner's): its
  sessions and tokens stop at once, with [what they
  play](#what-ends-with-a-sign-in) and what it cast
  ([casting.md](casting.md#who-may-cast)), and it can't sign in until enabled.
- **Deleting** an account deletes its profiles and their data: progress,
  ratings, lists, history, playlists, tokens. Requests it made stay, without
  its name.
- **Deleting a profile** deletes its data; the main profile can't be deleted
  without the account. Its sessions, what they play and what it cast end with it (moved to another
  profile, a child's device would be its parent's without the PIN); a
  profile doesn't delete itself.
- The person can download their profiles' data (history, ratings, lists) as
  JSON before deleting.

## Moving in

From Plex in version 1 (LIB-9; Jellyfin is only sketched, LIB-10;
[moving-in.md](moving-in.md)). Nothing moves
in from Pley: the two servers stay separate.

- Plex: each Plex Home user becomes a profile of one account (or joins a
  profile already named so); managed users keep their restrictions as
  limits where they map. A Home member with a Plex account of their own
  may instead become an account of their own, made by the move as an
  administrator makes one, with a link to choose a password. Friends the Plex server
  shares with don't come over; they are invited afresh.
- Jellyfin, only sketched (moving in from Jellyfin isn't planned): each user
  becomes an account with one main profile; an administrator can merge
  accounts into one account's profiles afterward.

## Security

- Everything above that limits attempts counts behind a proxy by each
  client's address (by its /64 for a public IPv6 one, for invitation codes,
  single sign-on starts, Quick Connect starts and the sign-in failures
  across every name), from proxies the owner named (by their forwarded
  header, [remote.md](remote.md#named-proxies)), never by a forwarded
  header from anywhere else. Built (RP1). Behind a proxy that isn't named, every request
  shares its address, so the limits per address act as limits for
  everyone; a named proxy's clients it gives no address for share one
  outside address.
- Sign-in names, passwords, PINs, codes, tokens and keys never appear in
  logs, errors or answers, but for the main profile's sign-in name as the
  Jellyfin-compatible API's `UserDto.Name`, to that account's own tokens.
- The pages that sign in, approve and manage accounts load nothing from
  outside the server.
- A change of role or limits applies to the profile's sessions and tokens
  at once, on their next request.

## Open questions

None at the moment.
