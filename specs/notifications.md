# Notifications

Status: **draft**. The server keeps profile history and choices and sends
web push for new episodes of followed shows, My List titles that become
available, requests ready to watch, downloads and account security, and to
administrators for backups, disks, libraries, connections, playback, Bosh's
address, accounts and updates. The web client has the bell, Follow and notification settings.
Email, ntfy and Discord are available when an administrator enables them.
Kinds for recordings, Live TV and other servers come later ([Phases](#phases)).
Meets NOTE-1 to NOTE-4 in the [overview](overview.md#notifications-note).

What the server tells people, and how: new episodes and recordings for
everyone, security events for the account's owner, failures and things to
act on for administrators; in the web client, by web push, by email, and
through notifier connections such as ntfy and Discord.

Contents: [Terms](#terms) · [For everyone](#for-everyone) ·
[Security](#security-notifications) · [For
administrators](#for-administrators) · [Channels](#channels) ·
[Choosing](#choosing) · [Grouping](#grouping) · [Quiet hours](#quiet-hours)
· [Downloads by web push](#downloads-by-web-push)
· [What a notification holds](#what-a-notification-holds) · [The notifier
role](#the-notifier-role) · [The API](#the-api) · [Phases](#phases) ·
[Errors](#errors) · [Limits](#limits) · [Security](#security) · [Open
questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Notification | One thing the server tells one profile, of one kind, about one subject |
| Kind | What it is about: `new_episodes`, `backup_failed`, … Each kind has an audience and defaults |
| Channel | How it reaches the person: the web client, web push, email, or a notifier connection |
| Notifier | A connection with the `Notifier` role ([The notifier role](#the-notifier-role)): ntfy, Discord, and others later |
| Summary | Notifications of routine kinds gathered into one, daily |

## For everyone

Each profile turns these on or off for itself. Not built yet
([Phases](#phases)): `recording_done`, `recording_at_risk`, requests approved
or declined, and titles from paired servers.

| Kind | When | Default |
|---|---|---|
| `new_episodes` | Episodes arrive of a show the profile follows ([automation.md](automation.md#following)) | On |
| `list_available` | A movie or show in My List becomes available, from any location or paired server | On |
| `recording_done` | A recording the profile scheduled finished, finished cut short, failed or was missed, with why ([live.md](live.md#recordings)) | On |
| `recording_at_risk` | A recording the profile scheduled can't get a provider connection: a day ahead, and again an hour before | On |
| `requests` | A request ready to watch, told once all of it the profile sees has arrived ([automation.md](automation.md#as-built-requests)), and from phase 8 approved or declined; ready to watch takes the place of `list_available` for the same work, unless the profile has `requests` off on every channel | On |
| `download_ready` | A converted download the profile asked for, in the web client or a native app, is ready, or failed, with why ([playback.md](playback.md#converted-downloads)); its device is told, and nudged when it's ready or stalled, by web push ([Downloads by web push](#downloads-by-web-push)) | On |

- What the profile's limits hide never causes a notification: a new
  episode of a show above its age limit, or in a library it can't see,
  says nothing.
- Copies of works it already has (a 4K copy of a movie it watched) don't
  count as new. Nor does a file that returns, one replaced by a better copy
  while the server still has a record of the old one (a day after it goes),
  a location back online, or an old copy whose match changes. A copy first
  found while its location is offline counts once the location is back. An
  episode less than a day old that joins another show when it's matched is
  news of that show, but not to anyone told of it already.
- A request is ready for a profile as the request's own state says, by the
  episodes that profile sees, so two who share one can be told at
  different times. It's told when the last of them arrives: an episode the
  profile doesn't see tells it nothing, nor does a change of its limits
  alone.
- A show in My List that becomes available is one notification. The
  episodes it came with, up to 10 minutes after the profile is told, aren't
  told apart from it, unless the profile has `list_available` off on every
  channel. A request that takes its place does the same once it's ready;
  until then its episodes are told as they arrive.
- When two works turn out to be the same and merge, their notifications
  stay, about the work that's left.

## Security notifications

The main profile always receives these notices in Bosh, even during
quiet hours. Outside Bosh, use only that profile's web push subscriptions
and, if email notifications are available to this profile, the account's
verified email address. Never include these events in other channels,
shared destinations, summaries or retries to another destination.

The following events trigger a notice.

- signed in on a new device or browser (one not seen in 90 days), with
  where and when, except the one the account was made on;
- password changed, a passkey added or removed, two-step sign-in turned on
  or off, recovery codes made again;
- an app password made, or a tool token once those
  [are built](accounts.md#apps-and-tools);
- signed out everywhere, or disabled, by an administrator;
- too many wrong passwords or codes on the account.

A new sign-in notice gives the browser and system or app and device,
whether the sign-in came from home or away when known, and the time in
the profile's time zone, else the server's.
It links to Sessions for a browser and to Apps and devices for an app,
as a new app password’s notice does.

Bosh remembers a [browser](accounts.md#sessions) or an app’s device ID
per account for 90 days after last use, even after sign-out. It forgets
one that isn’t signed in any more after its session or app is ended from
the account, its profile is deleted, everything is signed out or a
password change signs out elsewhere: its next sign-in is new. Without an
ID, each app sign-in counts as new.

The browser that makes its own account, in setup, by accepting an
invitation or at a first sign-in through a provider, is remembered
without a notice. The first sign-in to an account an administrator made
raises one.

The account’s main profile gets a private `security` notice when wrong
passwords reach either limit for the account (5 from one address or 50
in all in 15 minutes), or after 5 wrong second-step codes in 15 minutes.
The password limits also trigger `account_attacked` for administrators,
as do 20 failures across names from one outside address in 15 minutes.
The latter follows the [same network rules](accounts.md#passwords) as
sign-in and counts unknown names too. The administrator notice gives
no names, addresses or device details. A refused retry adds no notice.
While failures go on, the same limit for the same account and address is
told once a day, or again after an hour without reaching it. At most five
addresses a day are told for an account, and five across names, a public
IPv6 /64 counting as one. Steady
guessing then can’t use up the pushes and emails other security notices
need.

## For administrators

Sent to every administrator's main profile; each can turn kinds off for
themselves, except where marked. Not built yet ([Phases](#phases)):
`subscription_expiring`, and the Live TV and Servers kinds.

| Area | Kind | When |
|---|---|---|
| Backups | `backup_failed` (can't be turned off) | A backup failed, or none has succeeded in 2 days ([ops.md](ops.md#backups)) |
| Disks | `disk_low` (can't be turned off) | Free space below ops.md's thresholds ([ops.md](ops.md#disk-space)) |
| Libraries | `location_offline` | A location has been offline for 10 minutes ([scanning.md](scanning.md#finding-changes)) |
| Libraries | `scan_problems` | Files with problems (unreadable, and `.strm` addresses refused once [those files](scanning.md#strm-files) are read; [scanning.md](scanning.md#errors)); in the daily summary |
| Libraries | `move_finished` | A move from Plex finished, with its report, or failed ([moving-in.md](moving-in.md#progress-and-the-report)) |
| Connections | `connection_unhealthy` | A connection went offline and stayed so for 10 minutes (TMDB refusing its key, an SMTP or ntfy server unreachable), and when it recovers. A [server DNS outage](ops.md#health) raises no per-connection alerts ([integrations.md](integrations.md#health)). Opens Connections, or Automation for Radarr and Sonarr, where each can be tested |
| Connections | `subscription_expiring` | An IPTV subscription expires within 7 days, where the provider says ([live.md](live.md#providers)) |
| Live TV | `recording_failed` | Any recording failed or was cut short |
| Live TV | `connections_full` | Viewers were refused a channel for want of a provider connection, 3 times in a day |
| Playback | `transcoder_down` | The transcoder stopped answering, or lost its hardware encoder ([playback.md](playback.md#the-transcoder)) |
| Servers | `pairing_ended` | A pairing was ended by the other server ([pairing.md](pairing.md#ending)) |
| Servers | `pairing_unreachable` | A paired server unreachable for a day |
| Servers | `pairing_offer` | A sharing-back offer, or a new key, received ([pairing.md](pairing.md#sharing-back)) |
| Away | `away_unreachable` | Bosh's address failed every check for a day (its DNS lookup today, from away with pairing; [remote.md](remote.md#the-check)). Under consideration with the [away relay](considered/away-relay.md): the relay suspended it, with why |
| Away | `away_certificate_unexpected` (can't be turned off) | Under consideration with the [away relay](considered/away-relay.md): a certificate for the relay address that the server didn't ask for |
| Servers | `relay_busy` | The server's own relay at its limits for an hour ([pairing.md](pairing.md#relays)) |
| Accounts | `new_administrator` | Someone was made an administrator; not an owner who hands the server over, an administrator already |
| Accounts | `invitation_used` | An invitation was used |
| Accounts | `account_attacked` | Many wrong passwords on one account, or from one address across accounts ([accounts.md](accounts.md#passwords)) |
| Server | `update_available` | A new version, when the update check is on ([ops.md](ops.md#upgrades)) |

- A failure notifies once, then again only if it's still failing a day
  later, and once when it recovers. Recovery is told at least 10 minutes
  after the last alert, so a failure that comes and goes is one incident,
  and the last word is never that all is well while it isn't.
- A location removed while offline ends its incident with nothing said.
- A hardware encoder lost before a restart isn't told again daily: the
  machine may have none for good. It's told when one is back.
- A server that just started waits 2 minutes for its transcoder before
  `transcoder_down`.
- Administrators can see what still needs work in [the bell](#the-bell).

## The bell

One bell opens the active profile's notifications. Keep the bell visible
at zero unread. Show a numeric badge only for unread stories. Fill the bell
in the caution color when there are outstanding tasks. Announce both counts
separately in the accessible name and tooltip when present.

- Pin **Needs attention** above the stories for eligible administrators
  ([web.md](web.md#shape)). Derive it from current server state and the
  active profile's permissions. Recheck authorization at each destination.
  Never expose administrative tasks or their counts through the profile's
  notifications API. Refresh on state and profile changes. Recheck
  access to administrator stories and their unread counts on role changes.
- Link each task to the place to act. Opening it does not mark a story
  read. Keep the task until the condition clears, independent of read
  state, notification retention, delivery preferences and quiet hours.
  Resolution removes the task without deleting or reading the story.
- On desktop, preview up to three tasks and five stories. Offer a link
  to all tasks when there are more than three. Put unread stories first,
  newest first within each group. Keep links to history and notification
  settings visible. Phones and TVs open history directly.

### Notification history

Keep the latest 30 days, at most 500 per profile. Offer All and Unread,
newest first by creation time, grouped by the viewer's local date into
Today, Yesterday and Earlier. Apply the filter before paging. Keep all
current tasks above the history in a collapsible section regardless of
filter. Neither tasks nor their counts consume the history limit.

Opening the bell or history leaves read state alone. Opening a story
marks it read. The page also lets a person mark a single story read or
unread without following it. Marking it unread preserves its original
date and never repeats delivery. Update the badge, preview and filters
together. **Mark all as read** covers the profile's whole history through
the action's cutoff, including stories outside the preview or loaded page.
Later arrivals stay unread. Leave the current surface open.

## Channels

| Channel | What | Phase |
|---|---|---|
| **The web client** | A bell with a preview and [history](#notification-history), always on | 1d |
| **Web push** | To browsers and installed web apps (phones once the web app is on the home screen), by the Web Push standard with VAPID keys the server makes. Downloads have [rules of their own](#downloads-by-web-push) | 1d |
| **Email** | Off by default. Uses the mail server and the account's verified address when available to this profile | 1d |
| **ntfy**, **Discord** | Off by default. Each has its own audience and optional shared administrator destination | 1d |
| Telegram, Pushover, Gotify, webhooks | Notifier connections | With extensions (under consideration) |

- **Jellyfin's apps** show no server notifications, so people who use
  only those get web push (from the web client once), email, or a
  notifier.
- **Email addresses** are optional on accounts; one is used only after
  the person confirms it from a link sent to it.
- **Web push** keys (VAPID) are kept with `secret.key`'s secrets
  ([ops.md](ops.md#keys)); a subscription that the push service refuses
  is dropped.
- **Web push's details**, as built:
  - **Keys**: one P-256 key pair, made at first need from the server's
    random numbers, its private key sealed with a key derived from
    `secret.key` (XChaCha20-Poly1305). Read with another `secret.key` (a
    restore without it), it's made again, and every subscription is
    dropped: browsers subscribe again.
  - **Subscriptions** are kept per profile and device: one browser, one
    of the account's devices (playback.md's, which keep downloads), each
    with its endpoint and keys sealed the same way and bound to the
    pair. Subscribing again on a device replaces its subscription. Forgetting
    a device drops its subscriptions and queued deliveries. Each ends with the session it was made with, or the
    profile last checked in with there: signed out there or from
    Account → Sessions, replaced by another account's sign-in there, or
    expired, the subscription goes too (and the browser asks the new account
    afresh, [web.md](web.md#offline-downloads)), so a browser no one is signed in on
    is told nothing, nor holds a place among the profile's. Subscriptions are never in a backup, as the devices
    aren't; the key is, so the
    browsers' subscriptions still hold after a restore.
  - **Push services**: an endpoint must be `https`, on the usual port, at
    a browser's push service: Firebase Cloud Messaging
    (`fcm.googleapis.com`, `android.googleapis.com`; Chrome and the other
    Chromium browsers), Mozilla's (`updates.push.services.mozilla.com`),
    Apple's (`web.push.apple.com`, `*.push.apple.com`) and Windows'
    (`*.notify.windows.com`; Edge). Anything else is refused, so a
    subscription can't make the server send requests elsewhere; requests
    go through the outside client, to the public internet only, with the
    endpoint's path kept out of its logs.
  - **Sending**: the message encrypted for the browser alone (RFC 8291,
    `aes128gcm`), the server named by a VAPID signature (RFC 8292, ES256,
    for 12 hours) whose contact (`sub`) is the project's site,
    `https://bosh.media`, never a person's address; kept by the push
    service 12 hours for a device that's off (`TTL`), on a topic made from
    the message's tag (an HMAC keyed from `secret.key`, so push services
    aren't told it): a newer reminder of a device's downloads replaces the
    one still waiting, never another notification or another profile's on
    the same browser. `404` or `410` drops the
    subscription; another failure is tried again 20 minutes later, three
    times in all ([Errors](#errors)), and the same subscription sent again
    doesn't cut the wait short. A message too long to send is given up at
    once; a fault of the server's own (its database, its key) waits 20
    minutes the same way but is never given up, as it isn't the device's.

## Choosing

- Each profile has a table of kinds by channels, with defaults:
  - members: their kinds on, in the web client and by web push;
  - administrators: the same, plus their kinds, with `backup_failed`,
    `disk_low`, `transcoder_down` and `connection_unhealthy` by email too
    where email is available and verified;
  - security: always in Bosh, plus subscribed web push and verified email
    where available. A profile cannot opt out of these notices.
- A profile without an email or a push subscription simply doesn't get
  those channels; nothing is lost, the web client keeps everything.
- An account's other profiles (children's) get their own everyday kinds;
  security and administrators' kinds go only to main profiles.

## Grouping

- Notifications of one kind about one subject within 10 minutes are one:
  "4 new episodes of Severance", "3 recordings finished".
- `new_episodes` waits until an arriving season settles (no new episode
  of the show for 10 minutes), so a whole season is one notification.
  The profile must follow the show when the episode arrives and when
  the server makes the notification or sends a delayed push. The link
  opens the show. The title names the show and the count, the same in
  Bosh, push, email, ntfy and Discord. The count is only of the show's
  episodes the profile can play, looked up again whenever it's shown or
  sent, and the notification goes when none remain. A show with no title
  yet is counted without one ("4 new episodes"), and a title over 100
  characters is cut short. A push to a browser that has switched to
  another profile gives the count alone, as that profile may not be
  allowed the show. Two shows are two notifications; several held
  for one device are sent as one that names none ("2 notifications").
- Routine kinds (`scan_problems`, `invitation_used`) come as one **daily
  summary**, at a time the person chooses (09:00 by default), only when
  there is something in it. Scan problems gone by then are left out. What
  waited for one when a backup was made shows only in Bosh once that backup
  is restored.
- Failures and security notifications are sent at once.

## Quiet hours

- Each profile may set quiet hours (none by default), in its time zone.
  The client calls them **Pause notifications every day**: there, Quiet
  hours are only the server's, for
  [background work](scanning.md#background-work). The API keeps `quiet`.
- During them, push, email and notifiers hold everything but security
  notifications and `backup_failed` and `disk_low` past their second day,
  and send what was held, grouped, when they end. The web client's list
  fills as usual.

## Downloads by web push

Web push carries the other kinds too ([Channels](#channels)); these are
the rules for downloads alone. A browser can't download in the background
everywhere (an iPhone never does), so the server tells the device its
downloads wait for ([playback.md](playback.md#converted-downloads)), and a
tap opens the web client at Downloads, which collects; on Android, that
check-in hands the files to Background Fetch, so the app can be closed
again at once.
The message's shape is in [api.md](api.md#web-push-messages).

- **Ready** (`download_ready`): downloads became ready since the device
  last checked in, and it wasn't told of them. Told once its queue
  settles (nothing more for it queued or converting), or once the oldest
  has waited 15 minutes, so a season is one notification; never in the
  minute after the newest, which an open app collects by itself. "3
  downloads are ready for iPhone. Open Bosh to download them."
- **Failed** (`download_ready` too): downloads that failed on the server
  (`conversion`, `copy_gone`) since the device last checked in, grouped
  the same way, with why when there's one reason ("A download for iPhone
  couldn't be converted. Open Bosh to try again."). Failures due with a
  ready notification go with it, and the Downloads page says which.
  Those the device's own check-in failed (`not_allowed`) or it reported
  (`device`) aren't told: it knows.
- **Nudges** (`download_nudge`): a ready download still not collected 15
  minutes after the device was told ("3 downloads are ready for iPhone.
  Open Bosh to download them."), or a collection with no chunk fetched
  for 15 minutes ("Downloads paused on iPhone. Open Bosh to finish.").
  At most one every **3 hours** a device, and only about something newer
  than the last one, so a device left alone isn't told again and again.
- **Grouped per device**: one notification counts all the ready
  downloads for that device, every profile's of the account, as a
  device collects for them all
  ([playback.md](playback.md#converted-downloads)); counts alone, no
  titles. Whoever is subscribed on the device is told: a browser two
  profiles use has a subscription for each, and each is told (decided
  by the owner, #567).
- **Stopped by a check-in**: everything is counted from the device's
  last check-in by any of the account's profiles (or the profile's
  first subscribing there), so once Bosh opens there, nothing before is
  told or nudged: that check-in collects every profile's.
- **The device's alone**: a download is for one device and tells only
  that device. Never another account's, nor a disabled account's.
- **Words**: the device's name, as Downloads names it, and never a title,
  which a locked screen would show. In the profile's language, else the
  server's.
- **Quiet hours** hold reminders too. A check-in while quiet still clears
  what the device no longer needs.
- **Who may subscribe for downloads**: a session alone (not a token), for one of its
  account's devices that keep downloads, for a profile whose limits
  allow converted downloads. Once subscribed it's told of the device's
  downloads even if its limits change since, as opening Bosh there
  collects them for every profile.
- **The web client's side** (DL6) is [DESIGN.md](../DESIGN.md)'s Nudges
  and [web.md](web.md#offline-downloads)'s: asking, subscribing (again
  as the app opens should it have lapsed, and from the service worker
  when the browser changes it), the service worker showing the
  notification, and a tap opening Downloads.
- **No Background Fetch from the push itself**: the message holds no
  file's address (never a key), so the worker would have to check in on
  its own, which stops the nudges and acts on the downloads (keeping,
  removing, reporting) as the page's check-in does, racing a page open
  meanwhile; and the browser requires a notification for each push
  anyway, so its progress couldn't stand in for it. The tap's check-in
  hands the files over instead.
- **A subscription the server refuses** (the profile's 10 are used, or
  the device isn't the account's) turns the switch back off, saying why
  under it ([DESIGN.md](../DESIGN.md)'s Nudges; DL4b).

## What a notification holds

```json
{
  "id": 42,
  "kind": "new_episodes",
  "created_at": "2026-11-22T18:04:00Z",
  "title": "4 new episodes of Severance",
  "body": "Season 3, episodes 1 to 4",
  "subject": { "type": "work", "id": "0193…" },
  "link": "/works/0193…",
  "count": 4,
  "push_failed": false,
  "delivery_failures": [],
  "read": false
}
```

- Written in the profile's language, from the server's translations, at
  the time it's sent.
- **Linked** to the page it belongs to: the movie or show, Downloads, a
  finished move's report, or a page in Settings, such as Connections,
  which lists them all rather than opening the one it's about. The
  account's security notices open Sessions, or Apps and devices for an
  app, and a daily summary opens the history.
- **Never** a secret, a stream address, another profile's viewing, or a
  path a member couldn't see. Email, ntfy and Discord carry the title and
  body only. A push, encrypted for its browser, adds what the web client
  needs to show and open it, such as the page and the profile
  ([api.md](api.md#web-push-messages)).
- **Not built yet**: pictures, by a keyed address that expires, and links
  in email, ntfy and Discord, with the server's address people use from
  outside, where one is set, else the one it was last reached by.

## The notifier role

Email, ntfy and Discord each go through a connection with the `Notifier`
role ([integrations.md](integrations.md#roles)). Web push has no connection:
the server sends it to each browser's push service itself.

- The integrations are `smtp`, `ntfy` and `discord`, all built. Settings,
  secrets, health and budgets come from the shared layer.
- The role has no trait of its own. `smtp` sends an email made from a fixed
  template to one address; `ntfy` and `discord` share a sender that takes a
  target (a topic with its optional token, or a webhook) and the text.
- **First setup** starts in Settings → Connections. Add ntfy or Add
  Discord opens setup in Notifications. Save the ntfy HTTPS origin and
  audience, or just Discord's audience. Discord has no server-wide
  credentials. Cancel or Back leaves the configuration unchanged.
  Once added, manage these services and add the other in Notifications.
  Setting a service to Off preserves its configuration.
- **Availability** is set separately for ntfy, Discord and email
  notifications in Settings → Notifications by a confirmed administrator.
  Each starts **Off**. **Administrators only** allows the owner and every
  profile with the administrator role. Other profiles on their accounts
  do not inherit that access. **Everyone** allows every profile. There
  are no individual exceptions. Bosh and web push keep their own rules.
- **Shared destinations**. In either enabled mode, a confirmed
  administrator can set a shared ntfy topic or Discord webhook for
  server alerts. Even with **Everyone** selected, only administrators
  can manage or receive server alerts. Personal choices leave shared
  delivery unchanged.
  Never include personal security notices, viewing or individual sign-in
  details in a server alert. Only a confirmed administrator sets the
  ntfy server or the mail server.
- **[Shared mail server](integrations.md#mail-server)**. Saving
  the server in Settings → Connections does not enable email notifications. Disconnecting it
  stops verification links and email deliveries. Keep the audience
  and verified addresses. When an enabled audience lacks SMTP,
  Notifications links to the mail server setup in Connections.
- **Email notifications** require configured SMTP and a verified
  [account address](accounts.md#account-email). Only the main profile
  can use this channel. Hide it from other profiles, including tests.
  Link to Account → Email to manage the address. Keep sending to the
  verified address during a replacement. Recheck eligibility and the
  active verified address before sending. Availability covers every notification by email,
  including account security notices. Changing it leaves SMTP and
  address verification intact. Verification links and
  [email invitations](accounts.md#email-invitations) are independent of
  availability and notification preferences. Bosh sends no email for password
  recovery. Existing account recovery rules still apply.
- **Personal destinations** belong to a profile. In Account →
  Notifications, a profile can set its topic and optional access token
  for the configured ntfy server, or its own Discord webhook. Each is
  a secret. Replacing one sends what was waiting to the new one at once,
  with its tries starting again. Show the ntfy origin before asking for
  credentials. Warn that other readers of the topic or channel can see the message.
- **Losing access**. When the audience narrows or a role changes,
  immediately stop setup, tests, delivery and retries for profiles
  that no longer qualify. Drop their queued sends. Keep saved
  destinations paused and removable, with their choices intact. A
  return to eligibility resumes future sends only. Off also pauses
  shared targets. Switching between the two enabled modes keeps them
  active. Do not remove an account's verified address when pausing
  or disconnecting its notification delivery.
- **Changing the ntfy origin** requires confirmation. Invalidate every
  personal and shared topic, token and pending send bound to the old
  origin. Require fresh setup. Never forward a saved credential to a
  different server. Reject stale edits against the previous connection.
- A send that finds ntfy or Discord unreachable, or answering with a
  server error, takes its connection offline
  ([integrations.md](integrations.md#health)). Notifications stay in the
  web client. Each health check then asks the service itself, without a
  topic, webhook or token (`/v1/health` on the ntfy server, Discord's
  public gateway address), until it answers. A service that works isn't
  asked. A refused topic, webhook or token is the destination's failure,
  never the connection's.
- Extensions, if taken on, add notifiers as WebAssembly components, and
  webhooks may carry eligible events as JSON. The same security
  exclusions apply.

## The API

| Method | Path | What |
|---|---|---|
| `GET` | `/api/v1/notifications` | The profile's notifications, newest first, keyset pages. Optional `unread=true` filter. Return the profile's unread count. |
| `POST` | `/api/v1/notifications/read` | Set selected stories read or unread. Mark all read through a cutoff. Only the active profile’s stories. |
| `GET`, `PUT` | `/api/v1/notifications/settings` | The profile's kinds by channels, quiet hours, summary time |
| `GET` | `/api/v1/notifications/push?device=` | The server's VAPID public key (`applicationServerKey`), and whether the profile has a subscription on this device |
| `POST`, `DELETE` | `/api/v1/notifications/push` | Adds (`{ "device", "subscription": PushSubscription.toJSON() }`) or removes (`?device=`) this browser's push subscription for one of the account's devices |
| `GET`, `POST` | `/api/v1/notifications/destinations` | List available and paused services, test a saved or draft target, save or remove a destination |
| `GET`, `PUT`, `POST` | `/api/v1/server/notifications` | Confirmed administrators list services, set policy or manage shared destinations |
| `POST` | `/api/v1/notifications/test` | Sends a fixed test to the profile's enabled, connected channels |

- A new notification is also an event, `notification`, on the profile's
  event stream ([api.md](api.md#events)), so the bell updates at once.
- Scope: every route here needs the web client's own session, and those under
  `/api/v1/server` an administrator's with administration confirmed
  ([api.md](api.md#scopes)). Not built yet: reading a profile's own
  notifications with any `/api/v1` [token](accounts.md#apps-and-tools) of that
  profile, whatever its scopes.

The server checks committed changes every 30 seconds. A move finishing
or stopping queues `move_finished` with the run id. The completed move
opens the report, kept for a week. A stopped one opens Moving in.
The server checks backups, disk space, locations, connection health and
playback on the same pass. Confirmed administrators turn the daily
release check on or off with `PUT /api/v1/server/updates` and
`{"enabled": true}` or `false`. GET returns the current setting, off
initially. Each new stable version is announced once. A check that got
no answer is made again an hour later.

For new episodes, `body` is the season and episode, or the range when the
playable episodes form one continuous run ("Special 3" for a special),
and "Ready to watch" when they don't. `count` is how many there are.
History returns `items`, `next`, `unread` and `cutoff`. Send `next` as
`after` with a `limit` of 1 to 200. Story ids and the cutoff are integers.
Send `{"read": false, "ids": [42]}` to change individual stories or
`{"read": true, "through": 42}` with the cutoff to mark all read.
`push_failed` is true once a push is given up, and `delivery_failures`
lists each other channel that was given up ([Errors](#errors)). The event
stream says to refresh without carrying the story itself.

PUT settings takes the full table GET returned: read it again just
before a change, so another device's changes stay. Each key in `kinds`
has `bosh`, `push`, `email`, `ntfy` and `discord` switches. `quiet` is null or holds `from` and
`until`, minutes after midnight like `summary_at`. `time_zone` is an
IANA name or null to follow the server. Account security has no switch.
The test takes an empty body or an empty object. To subscribe a registered
browser without download reminders, send `downloads: false` alongside
`device` and `subscription`. The web client does so for a profile that
may not download, which still gets its other notifications.

Tests can also select one saved destination or validate a draft with
the same field restrictions. Use a fixed, non-sensitive message. Never
include a real notification in a test.

Send `service` and the current `revision` with changes. PUT takes
`audience` (`off`, `admins` or `everyone`), the `origin` for ntfy, and
`confirm: true` when replacing that origin. POST takes an `action`
(`save`, `remove` or `test`). Include a `target` for saves and draft tests
with the topic or webhook in `destination` and an optional ntfy `token`.
Saving a shared destination sends a test first.

Destination settings return the services available to the active profile, including
the ntfy origin only for an eligible profile. Return only a paused
status and a way to remove a previously saved, unavailable destination.
Check the current role and service audience on every write, test,
delivery and retry, including queued work and stale sessions. Profile
writes accept only the profile's choices and destination fields. Reject attempts to change service policy or set an
ntfy origin here. Only a confirmed administrator can change policy,
configure the server or send a shared test. Apply these checks on the
server even if a client omits the corresponding controls.

## Phases

- **Phase 1d**, built: every channel (the web client, web push, email, ntfy
  and Discord); the everyday kinds of the library, downloads among them;
  security, except for a new tool token, as tool tokens
  [aren't built](accounts.md#apps-and-tools); and administrators' kinds for
  backups, disks, libraries (`move_finished` among them), connections,
  playback, Bosh's address (`away_unreachable`), accounts and updates. The
  bell opens the report in a dialog over Moving in.
  A stopped move opens its progress and the reason it stopped.
- **Phase 2**: servers' kinds, for your own servers.
- **Phase 3**: recordings and Live TV kinds, and `subscription_expiring`.
- **Phase 4**: the kinds for friends' servers.
- **Requests**: ready to watch, for phase 7's requests, built; approved and
  declined come with phase 8 ([automation.md](automation.md#phase-8-approvals)).
- **Under consideration**: more notifiers and webhooks as extensions, and
  the [away relay](considered/away-relay.md)'s notices
  (`away_certificate_unexpected`, and the relay suspending the address).

## Errors

- A channel that fails (email refused, a push service's error, Discord
  answering `404`) is tried three times in all, 20 minutes apart, then
  dropped for that notification; the person sees "Couldn't send by email"
  in the web client, and a target that keeps failing is marked so in their
  settings until a delivery or a test of it works. A failed daily summary
  is marked on the summary in Bosh.
- A push to a subscription that's gone (the push service answers `404` or
  `410`) isn't tried again. The subscription is dropped at once, with
  whatever else waited for it, and the notification is marked as failed.
- A [download's push](#downloads-by-web-push) that fails, for either reason,
  isn't marked in the web client.
- A send that a limit keeps back (the mail limits, or a service that said
  to slow down) waits without spending a try or holding up other channels,
  and is grouped with others waiting. One that went nowhere doesn't count
  toward the hourly limit.
- An email the mail server may have accepted isn't sent again. It's marked
  as failed. An ntfy or Discord message whose answer is lost is tried
  again, so it can arrive twice.
- A notification never fails the thing it's about: a recording finishes
  whether or not its notification goes out.

## Limits

| What | Limit |
|---|---|
| Kept in the web client | 30 days, at most 500 per profile |
| Sent outside per profile | 20 an hour; past that, held into one "and 14 more". Security notifications count, but go at once |
| Push subscriptions | 10 per profile, one a device |
| Download nudges | One every 3 hours a device ([Downloads by web push](#downloads-by-web-push)) |
| Test sends, including draft and shared tests | 5 per profile per 10 minutes, 30 per server per 10 minutes. A test of all channels counts once against both limits |
| Notifier targets | One for ntfy and one for Discord per profile, and one of each shared |
| Email to one address | 50 a day, and 50 tests a day |

## Security

- Every notification is checked against the profile's access and limits
  when it's made and again when it's read: one about a work the profile
  can no longer see disappears from the list.
- Nobody is told what another person watches. Administrators' kinds
  speak of the server, never of a person's viewing.
- Email addresses, push subscriptions and notifier targets are secrets of
  the profile: never in answers to tokens, logs or support bundles.
- Enforce the same authorization, destination validation and outbound
  policy for drafts, tests, delivery and retries. Check again immediately
  before sending. For ntfy and Discord use
  [OutsideClient](integrations.md#outside-requests) without redirects. Never accept arbitrary message text for tests.
- **ntfy** uses one administrator-selected HTTPS origin, with no user
  information, path beyond `/`, query or fragment. Only that connection
  can grant local reach. Treat a topic as a single component of 1–64
  ASCII letters, digits, underscores or hyphens. Build the request at
  the configured origin. Neither field can change the host,
  path prefix or port, or add arbitrary headers. Send the optional token only as the
  credential for that origin.
- **Discord** accepts only `https://discord.com/api/webhooks/{id}/{token}`
  or its `/api/v{version}/webhooks/…` form. Require decimal ID and
  version, a nonempty URL-safe token (ASCII letters, digits, hyphens
  and underscores), standard HTTPS port, no credentials in the authority,
  query, fragment or additional path. Use public reach only. Keep the
  entire webhook URL out of diagnostics. Disable mentions in messages.
- Enforce test limits before making requests. Return `429` with
  `Retry-After` when exhausted. Tests have a separate budget so they
  cannot use up real alerts. Apply the external delivery limit above
  to personal destinations and the same limit per shared destination.
  All attempts, including tests and retries, use the connection's
  request budget. A retry cannot bypass a disabled service or send
  security notices to another channel.

## Open questions

None.
