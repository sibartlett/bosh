# Joining Bosh playback from Jellyfin apps

**Phase 1e.** The server adapter works with Jellyfin Web 12.4 in the [browser checks](../bench-results/2026-12-30-mac.md). A person starts a movie in Bosh on one
browser, one Apple TV over AirPlay, or several devices. On another
device they open SyncPlay in a Jellyfin app, choose the running play
and select Join. The app starts at the place the original players
have reached. Leaving stops playback in that app. Everyone else
keeps watching.

A Jellyfin remote such as Home Assistant can [control a saved group](jellyfin.md#saved-group-players).
That remote starts or controls playback **elsewhere**. SyncPlay adds
the app itself as a player. Both use the same Bosh session.

## How SyncPlay uses Bosh playback

Jellyfin apps use Bosh's [shared join operations](playback.md#joining-a-running-play).
Bosh supplies the [eligible plays](playback.md#finding-playback) for
the starting profile and manages the [join](playback.md#joining-without-interrupting-playback).
A future [Bosh web client](api.md#joining-from-a-browser) can join
the same session, even after a Jellyfin app has joined it.

## Jellyfin requests and events

The adapter runs inside Bosh. It uses the same coordinator as the
[web API](api.md#synchronized-sessions) through an internal interface
that accepts the authenticated caller. Keep web sign-ins and player
tickets private to their respective protocols. An app needs only its
own sign-in. No browser interception, second sign-in or Bosh extension
is needed in the released feature.

- Give each [offer](playback.md#finding-playback) its own `GroupId`.
  After a queue advance, new callers see a fresh id. Existing members
  keep the id they joined for their own lookups and events. A retired
  id cannot admit anyone else. Neither this id nor a saved group's
  remote id grants access.
- Require exactly one [socket](jellyfin.md#sessions-and-remote-control)
  for the app sign-in and device. Refuse an ambiguous Join. If another
  tab makes commands indistinguishable, end the binding and require
  a fresh Join once only one socket remains. Never move membership
  to whichever tab opened last. For an ambiguous Join only, send
  a generic `JoinGroupDenied` without group details to all sockets
  for that exact sign-in and device.
- Bind `PlaybackInfo` and direct stream requests to the reservation
  before opening a stream. Map `PlaySessionId` to that member and
  item. Accept `/Sessions/Playing`, progress and stopped reports only
  for the corresponding play.
- Jellyfin Web builds a direct stream URL without `PlaySessionId`.
  Its reports then give an empty play id. For a joined play only,
  return that stream's `PlaySessionId` as the media source id too.
  Require the same sign-in and current stream for either id. Ignore
  conflicting reports and reject conflicting loads. A repeat, retry
  or rejoin gets a new stream id. Never let a late range request or
  report start an ordinary play. This source id alone grants no access.
  Match ids with or without dashes, in either case. A shared prefix
  does not turn a title, catalog source or channel source into a stream.
  Keep [seek previews](jellyfin.md#trickplay) under the catalog id
  and the stream ids for the current load and two retries. Drop the
  old stream's preview key on replacement, cancellation or local stop.

Offer `JoinGroups` to app users with access to a video library. Keep `None` for callers without access. The following is the
initial compatibility surface. Paths under `/SyncPlay` take POST
unless marked GET.

| Request | Result |
| --- | --- |
| `GET /SyncPlay/List`, `GET /SyncPlay/{id}` | Return visible group summaries with `GroupId`, `GroupName`, `State`, `Participants` and `LastUpdatedAt`. Include only the caller's profile in participant names. Existing members can still read their session while paused or full. |
| `/Join` with `GroupId` | Accept the reservation and send `GroupJoined`, then `PlayQueue` to the joining socket. A 204 acknowledges acceptance. |
| `GET /GetUtcTime`, `/SyncPlay/Ping` | Return `RequestReceptionTime` and `ResponseTransmissionTime` in UTC on GET. Jellyfin Web sends half the measured round trip in milliseconds as Ping. |
| `/Ready`, `/Buffering` | Check the [sample](#keeping-time) against the current plan. Buffering while catching up affects only the newcomer. |
| `/SetIgnoreWait` | With `IgnoreWait: true`, suspend local playback and exclude this member from waits. With false, prepare a suspended member at the current place. Repeating either state is harmless. |
| `/Pause`, `/Unpause`, `/Seek` with `PositionTicks` | Change the shared clock. A seek while paused stays paused. Relay changes from Bosh and other remotes to the app too. |
| `/NextItem`, `/PreviousItem` | Check the current playlist entry. Advance once or return to the start of the current title, as in Bosh. |
| `/Leave` | Remove only the requesting app, send `GroupLeft` and stop its joined stream. Repeated leave is harmless. |
| `/Stop` | An authorized group Stop ends playback for all members. A player's ordinary stopped report cannot issue this command. |

Use the [Jellyfin sign-in rules](jellyfin.md#signing-in). Answer a
missing or inaccessible group with 404. A visible session that changed
or filled during join answers 409. On the requesting socket also send
`GroupDoesNotExist` for a 404 or `JoinGroupDenied` for a 409. A failed
join after acceptance sends `GroupLeft` and closes only the reserved stream.
Before `GroupLeft`, clear a published playlist on that socket with
an empty `Queue` update and `PlayingItemIndex: -1`. If the socket's
outbox cannot fit all three messages, give `GroupLeft` and Stop
priority over the queue update. Keep `LastUpdate`
increasing across a leave and rejoin. Jellyfin Web can finish looking
up a title after it receives Stop. Without the newer queue it can then
start the video as a separate play and write another History entry.
A nonmember cannot control a group by knowing its id. Bind commands
without a group id to the sender's current membership. Revoke the
binding on leave, socket loss, profile change or sign-out. Discard
late events, including stopped reports from an earlier play. A
reconnected app must choose Join again. Send `NotInGroup` to clear
stale membership on reconnect and on member-only calls without a
binding, including Ping and repeated Leave. Send group data only to
the authenticated app's identified socket. Unimplemented creation and
queue-editing requests leave the live queue unchanged and return an
error. Never acknowledge a change the server discarded.

An early stopped report for the bound play releases that stream and
suspends the member as for `IgnoreWait: true`. A suspended app keeps
its place within the device limit while connected, cannot control
playback or hold the session open alone, and must pass access and
stream checks again to resume. A failed initial load releases the
reservation. Ignore end reports until the member confirms playback
on the current plan. Allow 100 ms on either side of the copy's duration for rounding.
A verified end near that duration follows the usual end-of-item rules.
A joined stream can [share a video conversion](playback.md#shared-video-conversions)
with compatible players. Each app keeps its own token, play session,
media source and stream URLs. Canceling an encoding releases only that
app's stream, even when the app started the conversion.
If the app cancels a conversion, accept its stopped report until
a replacement opens. Allow the canceled source to select its copy
on a `PlaybackInfo` retry while the same reservation is vacant.
Once replaced, the old source cannot replace the new stream.
Without a stop or replacement, release the reservation after
ten seconds. A late progress report cannot undo a verified end. Only the coordinator advances the queue, once per
occurrence. A stopped report alone never skips a title.

### Keeping time

- Send `SyncPlayGroupUpdate` and `SyncPlayCommand` on the bound
  `/socket`. Send `StateUpdate` as the group waits, plays or pauses,
  including changes initiated outside Jellyfin. Commands identify
  the group and playlist entry and carry `EmittedAt` and `When`.
  Translate Bosh's monotonic clock into UTC at the boundary.
  Jellyfin uses 10,000 ticks per millisecond.
- Bosh owns Up next. Send only the current item in `PlayQueue`.
  Advance `LastUpdate` each time. `ItemId` identifies the work and
  `PlaylistItemId` this occurrence, even on a repeat. Check access
  before publishing an entry or opening its stream. Remove a player
  that lost access without naming the new title.
- On join send a paused queue with `Reason: NewPlaylist` only to
  the newcomer. On a title change send it to each active member.
  For suspended members send `Reason: Queue` on each title change,
  pause, resume and seek. Withhold playback commands so a stopped
  player stays closed. On local resume, Jellyfin Web loads its queue
  after the `SetIgnoreWait` response. Use the group's current place
  for the stream even if the app projects past the end. Let it load
  once, then use `Seek` to align it. Reject loads for old entries.
- Set `StartPositionTicks` to the projected place one second ahead on
  join. Jellyfin Web 12.4 with the exact device name `Chrome` gets
  1.25 seconds so it can load and still have 500 ms of notice without
  another seek. Keep one second if the extra time would reach the end
  of the title. Cap the position at the end. This changes only the
  first target. Release when the source reaches the measured position.
  Ready and Buffering report the app's **measured** `When`,
  `PositionTicks` and `IsPlaying`. Require the exact `PlaylistItemId`.
  Reject stale or future samples using the [clock limits](playback.md#playing-devices)
  and discard any taken before the current instruction. A valid
  Buffering report can lag by several seconds while the app waits
  to report the stall. The gap alone never invalidates it.
- Only Ready with `IsPlaying: false` completes preparation. On the
  first load the app can report before measuring its clock offset.
  If that paused sample has an unusable time, request a fresh reading
  once with `Seek` for the current plan. Never use the rejected sample
  for timing. Jellyfin Web adds time since `LastUpdate` on load, so
  allow a position from 100 ms before the target through the elapsed
  load time plus 100 ms ahead.
- Schedule `Unpause` when the source reaches the measured paused
  position. For example, if the app loaded at 67.3 seconds and the
  source is at 66, send 67.3 seconds with 1.3 seconds of lead. If the
  lead is too short or the reading misses the allowed range, send
  `Seek` to a fresh projection and wait for Ready within the original
  ten seconds. A newer pause, seek, item or stop cancels the old start.
- During a group hold, send `Seek` for the held position and await
  Ready within 100 ms of it. On resume, reuse confirmed readiness
  for the same paused stream and place if nothing has buffered,
  moved or changed since. Otherwise request it with `Seek` again.
  Never let a late Ready undo a pause. For Jellyfin Web 12.4
  reporting the exact device name `Chrome`,
  send the confirmed player a release time 35 ms before the common start
  after a hold. Allow at least 500 ms of notice for that player too.
  This accounts for motion starting after Ready. First loads and local
  corrective seeks keep their own schedules.
- During uninterrupted play, require preparation and release within
  ten seconds of joining. If playback pauses, follow the [paused
  join rules](playback.md#joining-without-interrupting-playback).
  Confirm moving playback on a timed Ready with `IsPlaying: true`
  for the released plan, sampled at or after release within 100 ms
  of the timeline.
  A moving Ready during loading or an initial `/Sessions/Playing`
  cannot confirm. Otherwise accept advancing unpaused progress on
  the bound stream after release. Jellyfin Web can space these reports
  ten seconds apart. Allow twelve seconds from release for confirmation.
  A group seek or resume that replaces the plan restarts that window
  at the new release. Cap the entire join at 30 seconds from acceptance.
  The newcomer's retries never extend a deadline. Until confirmed,
  the app cannot control or hold up the other players.
- Once confirmed, a stalled member follows the [normal group wait](playback.md#playing-devices).
  Jellyfin Web 12.4 defaults to leaving automatic drift correction off.
  A fresh moving Ready over 100 ms off the clock after a stall can
  trigger a correction on its own. For progress without a timestamp,
  compare the reported position with the clock at receipt. Require
  two consecutive advancing reports both over 100 ms ahead or both
  over 500 ms plus twice the last Ping behind. The larger allowance
  covers a position held by the client before sending. Skip this
  estimate without a Ping in the last 90 seconds or across a stall,
  seek or plan change.
- Correct only that player at a fresh projection. Compensate for
  measured release delay on that player only from timed moving Ready.
  Untimed progress can trigger a seek but cannot set the release delay.
  Bound each recovery to two
  attempts, one at a time. If both fail, leave playback running and
  report the gap. Reset the limit only on independent evidence of
  recovery, a user seek, a new stall or a new item. A correction's
  own Ready never resets it. Ping keeps membership alive but supplies
  no position. Arrival estimates never establish sync. Show timing
  as unverified without fresh timed samples. Keep reporting
  measured players' status separately. The whole group can claim
  **In sync** only when every player meets the measurement rule.

## Implementation and acceptance

Steps 1 and 2 are implemented. The server exposes `Api::joining()` as the
internal `targets::joining::Joining` interface. Each adapter keeps one
authenticated connection and its change channel per player. A change
only wakes the adapter. Read `current` again before sending a plan.
Use the private ticket with `Playback::play_synchronized` for that
player's stream. Drop the channel receiver on disconnect.

Use `Joining::feedback` for measured paused positions, progress
without timestamps and local suspension. Only timed samples can
establish sync. A suspended player gives up its stream and gets a
fresh ticket on resume. The socket stays bound to the same membership.

The automated checks use simulated players. Step 3 also has
[results with the released web client](../bench-results/2026-12-30-mac.md).
The desktop app, paired TV and speaker checks remain open.

1. **Shared discovery and joining.** Implement the [coordinator operations](playback.md#joining-a-running-play)
   and source attachment without Jellyfin types or routes. Test with
   two independent player connections using the internal interface.
   List and join an ordinary browser, an AirPlay cast and an existing
   session. Race first joins, retry, leave and rejoin. Exercise stale
   samples, replacement, limit exhaustion and failed preparation.
   Pause during join. Remove the last newcomer and check the original
   stream, queue, pause and reload behavior. Repeat after a failed join,
   during a hold, seek or rate correction and on a brief socket loss
   before and after confirmation. Deliver a delayed release after a
   local pause or seek and verify the viewer's action wins.
   Assert one session, one queue, one writer and uninterrupted playback.
2. **Jellyfin adapter.** Map the shared operations to the app policy,
   SyncPlay routes, clock, socket events, media requests and teardown.
   Have a Jellyfin app and a test player using the shared interface
   join the same play. Verify each sees the other's controls and can
   leave independently.
   Test two tokens with the same device id, another profile and another
   account, revoked permissions, late reports after leave, disconnect
   during startup, buffering, a repeated title and racing Next calls.
   Reject an old menu selection after a repeat, even after relisting.
   Exercise ambiguous tabs, clock skew on first join, late Ready,
   resume without a new Ready and delayed or missing confirmation.
   Advance after both kinds of local stop. Check silence until resume
   and a single load then. Resume after a long pause and a backward
   seek near the end. Check a group seek during confirmation and the
   overall deadline. Test sparse reports, a short stall, delayed
   Buffering and a constant startup delay that resists correction.
   A synchronized player reporting positions 250 ms late must never
   receive a corrective seek for that delay.
   Verify Home Assistant can still start an idle saved group and
   control it during playback.
3. **Interoperability.** Run the [Jellyfin comparison](../docs/jellyfin-comparison.md)
   and drive an unmodified Jellyfin Web client against Bosh without
   interception. Run [CLI-37](hand-checks.md#clients) and record app
   versions and limitations in [Apps tested](jellyfin.md#apps-tested).
   Check the phase 1e target of 100 ms separately from Bosh's stricter
   in-sync indicator and physical sound. Use default client settings.
   Check two Jellyfin Web limitations. A one-item playlist can hide
   Next, so advance from Bosh. An empty list with `JoinGroups` can
   show a message about lacking permission to create a group.

See [Apps tested](jellyfin.md#apps-tested) for the menu behavior.
The native server checks used silent video. The earlier prototype used a protocol adapter,
so its Apple TV run does not verify the native server.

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
