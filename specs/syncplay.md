# Joining Bosh playback from Jellyfin apps

**Proposed for phase 1e.** A person starts a movie in Bosh on one
browser, one Apple TV over AirPlay, or several devices. On another
device they open SyncPlay in a Jellyfin app, choose the running play
and select Join. The app starts at the place the original players
have reached. Leaving stops playback in that app. Everyone else
keeps watching.

Today Bosh answers `GET /SyncPlay/List` with an empty list and reports
`Policy.SyncPlayAccess` as `None`. A Jellyfin remote such as Home
Assistant can already [control a saved group](jellyfin.md#saved-group-players).
That remote starts or controls playback **elsewhere**. SyncPlay adds
the app itself as a player. Both use the same Bosh session.

## How SyncPlay uses Bosh playback

Jellyfin apps are the first to use Bosh's [shared join operations](playback.md#joining-a-running-play).
Bosh supplies the [eligible plays](playback.md#finding-playback) for
the starting profile and manages the [join](playback.md#joining-without-interrupting-playback).
A future [Bosh web client](api.md#joining-from-a-browser) can join
the same session, even after a Jellyfin app has joined it.

## Jellyfin requests and events

Implement the adapter inside Bosh. Use the same coordinator as the
[web API](api.md#synchronized-sessions) through an internal interface
that accepts the authenticated caller. Keep web sign-ins and player
tickets private to their respective protocols. An app needs only its
own sign-in. No browser interception, second sign-in or Bosh extension
is needed in the released feature.

- Map each Bosh offer to a Jellyfin `GroupId`. Keep that mapping
  through the first join. A saved group's remote id and a SyncPlay
  group id serve different purposes. Neither authorizes a join.
- Bind the app sign-in and device to one unambiguous
  [socket](jellyfin.md#sessions-and-remote-control). Translate the
  member's plan into SyncPlay events on that socket.
- Bind `PlaybackInfo` and direct stream requests to the reservation
  before opening a stream. Map `PlaySessionId` to that member and
  item. Accept `/Sessions/Playing`, progress and stopped reports only
  for the corresponding play.

Offer `JoinGroups` to eligible app users only once the full join path
works. Keep `None` for callers without access. The following is the
initial compatibility surface. Paths under `/SyncPlay` take POST
unless marked GET.

| Request | Result |
| --- | --- |
| `GET /SyncPlay/List`, `GET /SyncPlay/{id}` | Return visible group summaries with `GroupId`, `GroupName`, `State`, `Participants` and `LastUpdatedAt`. Include only the caller's profile in participant names. Existing members can still read their session while paused or full. |
| `/Join` with `GroupId` | Accept the reservation and send `GroupJoined`, then `PlayQueue` to the joining socket. A 204 acknowledges acceptance. |
| `GET /GetUtcTime`, `/SyncPlay/Ping` | Return `RequestReceptionTime` and `ResponseTransmissionTime` in UTC on GET. Accept the app's round-trip estimate on Ping. |
| `/Ready`, `/Buffering` | Match `PlaylistItemId`, `When`, `PositionTicks` and playback state against the participant's current plan. Buffering while catching up affects only the newcomer. |
| `/Pause`, `/Unpause`, `/Seek` with `PositionTicks` | Change the shared clock. A seek while paused stays paused. Relay changes from Bosh and other remotes to the app too. |
| `/NextItem`, `/PreviousItem` | Check the current playlist entry. Advance once or return to the start of the current title, as in Bosh. |
| `/Leave` | Remove only the requesting app, send `GroupLeft` and stop its joined stream. Repeated leave is harmless. |
| `/Stop` | An authorized group Stop ends playback for all members. A player's ordinary stopped report cannot issue this command. |

Use the [Jellyfin sign-in rules](jellyfin.md#signing-in). Answer a
missing or inaccessible group with 404. A visible session that changed
or filled during join answers 409. A failed join after acceptance sends
the app out of the group and closes only the reserved stream. A
nonmember cannot control a group by knowing its id. Bind commands
without a group id to the sender's current membership. Revoke the
binding on leave, socket loss, profile change or sign-out. Discard
late events, including stopped reports from an earlier play. A
reconnected app must choose Join again. Unimplemented creation and
queue-editing requests leave the live queue unchanged and return an
error. Never acknowledge a change the server discarded.

### Keeping time

- Send `SyncPlayGroupUpdate` and `SyncPlayCommand` on the bound
  `/socket`. Send `StateUpdate` as the group waits, plays or pauses,
  including changes initiated outside Jellyfin. Commands identify
  the group and playlist entry and carry `EmittedAt` and `When`.
  Translate Bosh's monotonic clock into UTC at the boundary.
  Jellyfin uses 10,000 ticks per millisecond.
- Send the current item as a paused `PlayQueue`. Its `ItemId` identifies
  the work. Its `PlaylistItemId` identifies this occurrence, including
  when the same work appears twice. Bosh owns Up next. On a title
  change, check access before publishing a new entry or opening its
  stream. Remove a player that lost access without naming the new title.
- Project the source's position to a future start. Use **the same
  position** for `StartPositionTicks` and the scheduled `Unpause` at
  `When`. For example, at 65 seconds with two seconds of lead, load
  at 67 seconds. If Ready arrives one second later, one second remains.
  If it arrives too late, prepare the newcomer at a fresh projection
  within the original ten-second join deadline. A newer pause, seek,
  item or stop cancels the old start. Never resume a paused source
  because an old Ready arrived.
- Once confirmed, a stalled member follows the [normal group wait](playback.md#playing-devices).
  Jellyfin apps correct their own playback rate. Keep membership
  liveness separate from position freshness. Ping cannot confirm
  playback or substitute for a fresh reading. Sparse reports must
  never earn an unverified in-sync status.

## Implementation and acceptance

Build in this order. Keep the feature unadvertised until the paths
work together.

1. **Shared discovery and joining.** Implement the [coordinator operations](playback.md#joining-a-running-play)
   and source attachment without Jellyfin types or routes. Test with
   two independent player connections using the internal interface.
   List and join an ordinary browser, an AirPlay cast and an existing
   session. Race first joins, retry, leave and rejoin. Exercise stale
   samples, replacement, limit exhaustion and failed preparation.
   Assert one session, one queue, one writer and uninterrupted playback.
2. **Jellyfin adapter.** Map the shared operations to the app policy,
   SyncPlay routes, clock, socket events, media requests and teardown.
   Have a Jellyfin app and a test player using the shared interface
   join the same play. Verify each sees the other's controls and can
   leave independently.
   Test two tokens with the same device id, another profile and another
   account, revoked permissions, late reports after leave, disconnect
   during startup, buffering, a repeated title and racing Next calls.
   Verify Home Assistant can still start an idle saved group and
   control it during playback.
3. **Interoperability.** Run the [Jellyfin comparison](../docs/jellyfin-comparison.md)
   and drive an unmodified Jellyfin Web client against Bosh without
   interception. Run [CLI-37](hand-checks.md#clients) and record app
   versions and limitations in [Apps tested](jellyfin.md#apps-tested).
   Check the phase 1e target of 100 ms separately from Bosh's stricter
   in-sync indicator and physical sound.

The local prototype exercised the menu, join, controls and leave with
a protocol adapter and silent video. It used one profile and included
a calibrated physical Apple TV. It establishes feasibility. Native
server support, other clients, long sessions and speaker timing still
need verification.

Later work includes joining already paused playback, other eligible
profiles of the account, creating sessions with `/SyncPlay/New`,
starting from Jellyfin and editing the queue through SyncPlay. Joining
never saves the app in a device group.

## Watch parties

**Under consideration, after phase 1e.** A Jellyfin app could use
the same SyncPlay list and Join action for [watch parties](playback.md#watch-parties).
Use `GroupName` to distinguish the choices in a single list.

| What the caller can join | Example in SyncPlay |
| --- | --- |
| Personal playback on one device | Kitchen TV |
| Personal playback on a saved group | Downstairs |
| An invitation from Sam | Watch party · Sam |
| An invitation to a named party | Watch party · Friday movie night |

Use the party name when supplied and the host's display name otherwise.
Reserve the **Watch party ·** prefix in the list. If a personal name
starts with it, prepend **Device ·** or **Device group ·** for display
only. Distinguish duplicate party names with an ordinal.

Give the party its own `GroupId`. Never infer permissions from a name
or reuse the host's personal id. Show an invitation only to its intended
profile. Once that profile joins, offer its own playback on additional
devices without a second invitation entry. List party participants by
profile, once each, only after joining. Keep personal membership private.

Test with a host watching on a saved group, an invited profile and an
uninvited account. Verify the guest sees only the party, can leave one
screen independently and cannot bypass the host's controls through a
second screen. After revocation, both lookup and Join with the old id
must return 404, as they do for the uninvited account.
