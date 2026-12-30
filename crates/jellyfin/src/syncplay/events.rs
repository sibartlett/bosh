//! Translate the current instruction on the socket task. No queue
//! containing a work id or a ticket waits in the remote's outbox.

use super::*;
use crate::sessions::socket_message;

fn state(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Play => "Playing",
        SyncMode::Pause => "Paused",
        _ => "Waiting",
    }
}

pub(super) fn summary(j: &Jellyfin, id: Uuid, name: &str, participant: &str, mode: SyncMode) -> Value {
    json!({"GroupId":hex(id),"GroupName":name,"Participants":[participant],"State":state(mode),
        "LastUpdatedAt":iso(j.inner.context.now_ms())})
}

fn update(j: &Jellyfin, id: Uuid, kind: &str, data: Value) -> String {
    socket_message(&j.inner, "SyncPlayGroupUpdate", Some(json!({"GroupId":hex(id),"Type":kind,"Data":data})))
}

impl Player {
    pub(super) fn notice(&self, j: &Jellyfin, kind: &str) {
        let _ = self.outbox.try_send(update(j, Uuid::nil(), kind, Value::Null));
    }

    pub(super) fn left(&self, j: &Jellyfin, b: &Binding) {
        let id = b.member.offer;
        let _ = self.outbox.try_send(update(j, id, "GroupLeft", hex(id).into()));
        if b.sent.as_ref().is_some_and(|s| !s.suspended) {
            let stop = crate::sessions::playstate_message(&j.inner, "Stop", None, self.connection.who.profile);
            let _ = self.outbox.try_send(stop);
        }
    }

    pub(in crate::syncplay) async fn messages(&self, j: &Jellyfin) -> Option<(Membership, Vec<String>)> {
        let _gate = self.gate.lock().await;
        let (m, current) = self.current(j).await.ok()?;
        let mut binding = self.binding();
        let b = binding.as_mut().filter(|b| b.member == m)?;
        let clock = &j.inner.context;
        let now = clock.now_ms();
        let plan = &current.plan;
        let mut messages = vec![];
        let id = m.offer;
        let mode = current.group_mode;
        if b.sent.is_none() {
            messages.push(update(j, id, "GroupJoined", summary(j, id, &b.name, &b.participant, mode)));
        }
        let changed = b.sent.as_ref().is_none_or(|s| s.entry != current.entry);
        let revised = b.sent.as_ref().is_none_or(|s| s.revision != plan.revision);
        let transition = b.sent.as_ref().is_none_or(|s| s.group_mode != mode);
        let command_due = if b.resume { current.media.is_some() } else { revised };
        let ticks = plan.position_ms.saturating_mul(TICKS_PER_MS);
        let entry = hex(current.entry);
        if changed || current.suspended && (revised || transition) {
            b.last_update = now.max(b.last_update + 1);
            let queue = json!({
                "Reason": if current.suspended { "Queue" } else { "NewPlaylist" },
                "Playlist":[{"ItemId":hex(plan.work?),"PlaylistItemId":entry}],
                "PlayingItemIndex":0,"LastUpdate":iso(b.last_update),
                "StartPositionTicks":ticks,"IsPlaying":current.suspended && mode == SyncMode::Play,
                "ShuffleMode":"Sorted","RepeatMode":"RepeatNone"
            });
            messages.push(update(j, id, "PlayQueue", queue));
            b.resume = false;
        } else if !current.suspended && command_due {
            let command = match plan.mode {
                SyncMode::Play => Some("Unpause"),
                SyncMode::Prepare if current.ready => None,
                _ => Some("Seek"),
            };
            if let Some(command) = command {
                let when = now + (plan.at_ms - context::ms(clock.clock().elapsed())).max(0);
                let data = json!({"GroupId":hex(id),"PlaylistItemId":entry,"PositionTicks":ticks,
                    "Command":command,"EmittedAt":iso(now),"When":iso(when)});
                messages.push(socket_message(&j.inner, "SyncPlayCommand", Some(data)));
            }
            b.resume = false;
        }
        if transition {
            let reason = match mode {
                SyncMode::Play => "Unpause",
                SyncMode::Pause => "Pause",
                _ => "Buffering",
            };
            messages.push(update(j, id, "StateUpdate", json!({"State":state(mode),"Reason":reason})));
        }
        b.sent = Some(Sent {
            entry: current.entry,
            revision: plan.revision,
            group_mode: mode,
            suspended: current.suspended,
        });
        Some((m, messages))
    }
}

impl Open {
    pub(crate) async fn messages(&self) -> Option<(Membership, Vec<String>)> {
        self.player.messages(&self.jellyfin).await
    }

    pub(crate) fn member(&self) -> Option<Membership> {
        self.player.binding().as_ref().map(|b| b.member)
    }
}
