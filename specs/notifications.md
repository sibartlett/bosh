# Notifications

Status: **draft**. Expect changes; nothing here is implemented yet.
Meets NOTE-1 to NOTE-4 in the [overview](overview.md#notifications-note).

What the server tells people, and how: new episodes and recordings for
everyone, security events for the account's owner, failures and things to
act on for administrators; in the web client, by web push, by email, and
through notifier connections such as ntfy and Discord.

Contents: [Terms](#terms) · [For everyone](#for-everyone) ·
[Security](#security-notifications) · [For
administrators](#for-administrators) · [Channels](#channels) ·
[Choosing](#choosing) · [Grouping](#grouping) · [Quiet hours](#quiet-hours)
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

Each profile turns these on or off for itself:

| Kind | When | Default |
|---|---|---|
| `new_episodes` | Episodes arrive of a show the profile follows ([automation.md](automation.md#following)) | On |
| `list_available` | A movie or show in My List becomes available, from any location or paired server | On |
| `recording_done` | A recording the profile scheduled finished, finished cut short, failed or was missed, with why ([live.md](live.md#recordings)) | On |
| `recording_at_risk` | A recording the profile scheduled can't get a provider connection: a day ahead, and again an hour before | On |
| `requests` | A request approved, declined or ready to watch (phase 8) | On |
| `download_ready` | A converted download the profile asked for, in the web client or a native app, is ready, or failed, with why ([playback.md](playback.md#converted-downloads)); its device is nudged by web push when it's ready or stalled (DL5, web push brought forward for these kinds only) | On |

- What the profile's limits hide never causes a notification: a new
  episode of a show above its age limit, or in a library it can't see,
  says nothing.
- Copies of works it already has (a 4K copy of a movie it watched) don't
  count as new.

## Security notifications

Sent to the account's main profile, always on, never held by quiet hours,
by every channel the person has set up:

- signed in on a new device or browser (one not seen in 90 days), with
  where and when;
- password changed, a passkey added or removed, two-step sign-in turned on
  or off, recovery codes made again;
- an app password or tool token made;
- signed out everywhere, or disabled, by an administrator;
- too many wrong passwords or codes on the account.

They name the device and place as the sign-in saw them
([accounts.md](accounts.md#sessions)), and link to Sessions to sign it out.

## For administrators

Sent to every administrator's main profile; each can turn kinds off for
themselves, except where marked:

| Area | Kind | When |
|---|---|---|
| Backups | `backup_failed` (can't be turned off) | A backup failed, or none has succeeded in 2 days ([ops.md](ops.md#backups)) |
| Disks | `disk_low` (can't be turned off) | Free space below ops.md's thresholds ([ops.md](ops.md#disk-space)) |
| Libraries | `location_offline` | A location has been offline for 10 minutes ([scanning.md](scanning.md#finding-changes)) |
| Libraries | `scan_problems` | Files with problems (unreadable, `.strm` addresses refused; [scanning.md](scanning.md#errors)); in the daily summary |
| Libraries | `move_finished` | A move from Plex finished, with its report, or failed ([moving-in.md](moving-in.md#progress-and-the-report)) |
| Connections | `connection_unhealthy` | A connection went offline and stayed so for 10 minutes (TMDB refusing its key, an SMTP or ntfy server unreachable), and when it recovers ([integrations.md](integrations.md#health)) |
| Connections | `subscription_expiring` | An IPTV subscription expires within 7 days, where the provider says ([live.md](live.md#providers)) |
| Live TV | `recording_failed` | Any recording failed or was cut short |
| Live TV | `connections_full` | Viewers were refused a channel for want of a provider connection, 3 times in a day |
| Playback | `transcoder_down` | The transcoder stopped answering, or lost its hardware encoder ([playback.md](playback.md#the-transcoder)) |
| Servers | `pairing_ended` | A pairing was ended by the other server ([pairing.md](pairing.md#ending)) |
| Servers | `pairing_unreachable` | A paired server unreachable for a day |
| Servers | `pairing_offer` | A sharing-back offer, or a new key, received ([pairing.md](pairing.md#sharing-back)) |
| Away | `away_unreachable` | The away address failed its check twice in a row, or the away relay suspended it, with why ([remote.md](remote.md#the-check)) |
| Away | `away_certificate_unexpected` (can't be turned off) | A certificate for the relay address that the server didn't ask for ([remote.md](remote.md#the-away-relay)) |
| Servers | `relay_busy` | The server's own relay at its limits for an hour ([pairing.md](pairing.md#relays)) |
| Accounts | `new_administrator` | Someone was made an administrator |
| Accounts | `invitation_used` | An invitation was used |
| Accounts | `account_attacked` | Many wrong passwords on one account, or from one address across accounts ([accounts.md](accounts.md#passwords)) |
| Server | `update_available` | A new version, when the update check is on ([ops.md](ops.md#upgrades)) |

- A failure notifies once, then again only if it's still failing a day
  later, and once when it recovers.
- The top bar's indicator shows administrators what is still failing
  ([web.md](web.md#shape)); the notification is the nudge, not the
  record.

## Channels

| Channel | What | Phase |
|---|---|---|
| **The web client** | A bell with the list, unread first, kept 30 days; always on | 1d |
| **Web push** | To browsers and installed web apps (phones once the web app is on the home screen), by the Web Push standard with VAPID keys the server makes | 1d |
| **Email** | Through an `smtp` notifier connection the owner sets up, to each account's verified address | 1d |
| **ntfy**, **Discord** | Notifier connections, set per person (their own topic or webhook) or for administrators as a group | 1d |
| Telegram, Pushover, Gotify, webhooks | Notifier connections | 7, with extensions |

- **Jellyfin's apps** show no server notifications, so people who use
  only those get web push (from the web client once), email, or a
  notifier.
- **Email addresses** are optional on accounts; one is used only after
  the person confirms it from a link sent to it.
- **Web push** keys (VAPID) are kept with `secret.key`'s secrets
  ([ops.md](ops.md#keys)); a subscription that the push service refuses
  is dropped.

## Choosing

- Each profile has a table of kinds by channels, with defaults:
  - members: their kinds on, in the web client and by web push;
  - administrators: the same, plus their kinds, with `backup_failed`,
    `disk_low`, `transcoder_down` and `connection_unhealthy` by email too
    where email is set up;
  - security: every channel the person has, always.
- A profile without an email or a push subscription simply doesn't get
  those channels; nothing is lost, the web client keeps everything.
- An account's other profiles (children's) get their own everyday kinds;
  security and administrators' kinds go only to main profiles.

## Grouping

- Notifications of one kind about one subject within 10 minutes are one:
  "4 new episodes of Severance", "3 recordings finished".
- `new_episodes` waits until an arriving season settles (no new episode
  of the show for 10 minutes), so a whole season is one notification.
- Routine kinds (`scan_problems`, `invitation_used`) come as one **daily
  summary**, at a time the person chooses (09:00 by default), only when
  there is something in it.
- Failures and security notifications are sent at once.

## Quiet hours

- Each profile may set quiet hours (none by default), in its time zone.
- During them, push, email and notifiers hold everything but security
  notifications and `backup_failed` and `disk_low` past their second day,
  and send what was held, grouped, when they end. The web client's list
  fills as usual.

## What a notification holds

```json
{
  "id": "0193…",
  "kind": "new_episodes",
  "created_at": "2026-11-22T18:04:00Z",
  "title": "4 new episodes of Severance",
  "body": "Season 3, episodes 1 to 4",
  "subject": { "type": "work", "id": "0193…" },
  "link": "/works/0193…",
  "picture": "/api/v1/…",
  "read": false
}
```

- Written in the profile's language, from the server's translations, at
  the time it's sent.
- **Linked** to what it's about: the episode, the connection, the backup
  page, the session to sign out.
- **Never** a secret, a stream address, another profile's viewing, or a
  path a member couldn't see. Push and email carry the title and body
  only; pictures by a keyed address that expires.
- Outside the web client, an address in a link uses the server's address
  people use from outside, where one is set, else the one it was last
  reached by.

## The notifier role

```rust
/// Sends notifications somewhere outside: an email, a push, a chat message.
#[async_trait]
pub trait Notifier: Send + Sync {
    /// What it can carry: pictures, links, priority, grouping.
    fn capabilities(&self) -> NotifierCapabilities;

    /// Sends one notification to one target (an address, a topic, a webhook).
    async fn send(&self, target: &NotifierTarget, message: &Message) -> Result<Sent>;
}
```

- A connection with the role ([integrations.md](integrations.md#roles)),
  so settings, secrets, the "Test" button, health and budgets come from the
  shared layer. `smtp`, `ntfy` and `discord` in phase 1d.
- **Targets** belong to a person (their ntfy topic, their Discord
  webhook) or to administrators as a group (the household's Discord
  channel). A person's target is set by them under Account →
  Notifications, and is a secret.
- A notifier that keeps failing goes offline
  ([integrations.md](integrations.md#health)), and its notifications stay in
  the web client.
- Extensions, if taken on, add notifiers as WebAssembly components, and
  webhooks carry every notification as JSON for anything else.

## The API

| Method | Path | What |
|---|---|---|
| `GET` | `/api/v1/notifications` | The profile's notifications, newest first, keyset pages; `unread` counts |
| `POST` | `/api/v1/notifications/read` | Marks ones (or all before a time) read |
| `GET`, `PUT` | `/api/v1/notifications/settings` | The profile's kinds by channels, quiet hours, summary time |
| `POST`, `DELETE` | `/api/v1/notifications/push` | Adds or removes this browser's push subscription |
| `POST` | `/api/v1/notifications/test` | Sends a test to each of the profile's channels |

- A new notification is also an event, `notification`, on the profile's
  event stream ([api.md](api.md#events)), so the bell updates at once.
- Scope: a profile's own notifications need only a session, or any `/api/v1`
  token of that profile whatever its scopes; settings, push and test the web
  client's own session.

## Phases

- **Phase 1d**: every channel (the web client, web push, email, ntfy and
  Discord); the everyday kinds of the library, security, and
  administrators' kinds for backups, disks, libraries (`move_finished`
  among them), connections, playback, accounts and updates. Until then, a
  move from Plex shows its report on its own screen.
- **Phase 2**: servers' kinds, for your own servers.
- **Phase 3**: recordings and Live TV kinds, and `subscription_expiring`.
- **Phase 4**: the kinds for friends' servers.
- **Phase 8**: requests.
- **Under consideration**: more notifiers and webhooks as extensions.

## Errors

- A channel that fails (email refused, push subscription gone, Discord
  answering `404`) is retried three times over an hour, then dropped for
  that notification; the person sees "Couldn't send by email" in the web
  client, and a target that keeps failing is marked so in their settings.
- A notification never fails the thing it's about: a recording finishes
  whether or not its notification goes out.

## Limits

| What | Limit |
|---|---|
| Kept in the web client | 30 days, at most 500 per profile |
| Sent outside per profile | 20 an hour; past that, held into one "and 14 more" |
| Push subscriptions | 10 per profile |
| Notifier targets | 5 per profile |
| Email to one address | 50 a day |

## Security

- Every notification is checked against the profile's access and limits
  when it's made and again when it's read: one about a work the profile
  can no longer see disappears from the list.
- Nobody is told what another person watches. Administrators' kinds
  speak of the server, never of a person's viewing.
- Email addresses, push subscriptions and notifier targets are secrets of
  the profile: never in answers to tokens, logs or support bundles.
- Notifiers reach outside services through the outside client, with its
  rules on addresses and redirects
  ([integrations.md](integrations.md#outside-requests)).

## Open questions

None.
