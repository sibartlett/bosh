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

## What the app can join

The first release offers **manual joins by the profile that started
playback**. An app signs in as that profile on the same account.
Other profiles keep their existing [Bosh controls](playback.md#playing-devices).
A different home account sharing a TV gets no SyncPlay entry for it.

| Playing in Bosh | What the SyncPlay menu offers |
| --- | --- |
| One Bosh browser that can attach to its current play | The playing browser's name |
| One compatible Apple TV playing a Bosh AirPlay cast | The TV's name |
| A running saved group, even with one confirmed player | The group's name when the session started |
| A running one-time selection | A name based on the first visible player and the number of others |
| An idle saved group or an offline device | Nothing |
| An ordinary Jellyfin stream, another sender's cast, live TV, music or an offline download | Nothing |

Offer one entry per running session. Once devices play in a session,
suppress their individual entries. Two independent plays of the same
movie stay separate. Disambiguate duplicate names with a visible
device name or an ordinal. Editing or deleting a saved group leaves
its running session joinable. A saved group and a live session have
separate identities.

Offer a join only while on-demand video is advancing, the starting
players are confirmed, the app can play the title and there is room
under the [ten-device limit](api.md#synchronized-sessions). Exclude
a player changing titles, an unresolved handoff and a pending remote
start. A paused session keeps its members and controls. It accepts
new SyncPlay joins after resume. Listing never starts playback,
reserves a stream, contacts a receiver or changes the queue.

Check current profile access, playback limits and [TV permissions](casting.md#who-may-cast)
on listing, join, control and each title change. Withhold the whole
entry if its identity or access can't be verified. Recheck before
sending an update. Never reveal another profile's activity, hidden
device names, addresses, stream keys or Bosh tickets. Losing home
access while a TV participates blocks further control as in Bosh.
Leave remains available.

## Joining without interrupting playback

1. **Select.** Give each offer an opaque `GroupId` scoped to the
   running play. Remember which session, queue entry and player
   connection the app saw. Recheck all three on Join. A stale selection
   must never join a replacement, even on the same device playing the
   same movie. Keep the group's identity when the first join succeeds.
   Expire the offer when playback ends. Restarting the server restores
   saved groups only.
2. **Reserve.** Bind the caller's app sign-in, profile, device and live
   [socket](jellyfin.md#sessions-and-remote-control) to one pending
   participant. Require an unambiguous connection. A device id alone
   grants no control. Repeating the same Join returns the existing
   membership. Refuse a conflicting join until the app leaves. While
   pending, the app can report readiness or leave, but cannot control
   the source. Count pending joins toward capacity. Two simultaneous
   first joins can create only one session and one queue.
3. **Keep the source.** For one ordinary play, verify the exact live
   playback, copy, owner and device together. Get a fresh, timed
   position from the playing tab or the existing AirPlay connection.
   If the source stops, stalls, seeks or changes before the transfer,
   sample again or refuse the join. Transfer the existing stream,
   ordered queue, responsibility for saving progress and stream
   accounting together.
   A [capable browser](api.md#attaching-to-a-running-browser) attaches
   the plan to its current media element. The server keeps the Apple
   TV's connection and loaded item. Neither receives a pause, seek,
   reload or second Play to accommodate the newcomer. An existing
   group keeps its clock and original members.
4. **Prepare the app alone.** Use the app's device profile, copy,
   quality and tracks. Bind `PlaybackInfo` and direct stream requests
   to the reservation before opening a stream. Map the app's
   `PlaySessionId` to that member and item. Accept `/Sessions/Playing`,
   progress and stopped reports only for the corresponding play.
   Confirm membership only on that player's own playing report.
   A failed load, disconnect or missed readiness deadline releases
   only the pending member. Keep the original play running, even if
   it now occupies a session of one. If the last confirmed player
   leaves before the app starts, cancel the pending join. Once confirmed,
   the app can keep playing alone with the same queue.
5. **Continue.** Use the [shared queue and progress rules](playback.md#playing-devices).
   One profile consumes one stream allowance and writes one History
   row and resume point for the play. Each conversion counts separately.
   A retry, track switch or late progress report cannot open an
   independent play. Preserve local volume and mute choices. Never
   change a saved group's members.

## Jellyfin requests and events

Implement the adapter inside Bosh. Use the same coordinator as the
[web API](api.md#synchronized-sessions) through an internal interface
that accepts the authenticated caller. Keep web sign-ins and player
tickets private to their respective protocols. An app needs only its
own sign-in. No browser interception, second sign-in or Bosh extension
is needed in the released feature.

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
- When an adopted Apple TV resumes, distinguish a paused frame from
  a seek that replaced the item. Use the receiver's measured release
  delay for that case when available. With no estimate, observe the
  receiver and correct it against the group clock. Allow brief startup
  buffering before the first advancing frame without repeatedly
  pausing the group. Bound that interval and test a genuine stall.

## Implementation and acceptance

Build in this order. Keep the feature unadvertised until the paths
work together.

1. **Coordinator and players.** Support joining an advancing session
   without holding it, then adopting an ordinary browser or AirPlay
   play. Exercise stale samples, simultaneous joins, replacement,
   limit exhaustion and failed preparation. Assert source continuity,
   one queue, one writer and no commands to an unrelated player.
2. **App membership and media.** Add the policy, filtered list, clock,
   app socket events, ticket-bound streaming, controls and teardown.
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
starting from Jellyfin and editing the queue through SyncPlay. Automatic
enrollment of apps in saved groups and invitations across accounts are
outside this proposal.
