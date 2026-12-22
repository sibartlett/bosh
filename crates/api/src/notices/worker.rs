//! Turn committed events into stories, then try the due deliveries.
//! All database locks are released before contacting a push service.
use super::{changed, episodes, render};
use crate::Api;
use db::DbError;
use notifications::{
    PushError, delivery,
    inbox::{self, Channels, WINDOW},
};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

pub(super) type Error = Box<dyn std::error::Error + Send + Sync>;

impl Api {
    /// One pass of the server's notification worker, also used with a
    /// manual clock in tests.
    pub async fn notify(&self) -> Result<(), Error> {
        let state = &self.state;
        let now = state.context.now_ms();
        for mut event in inbox::pending(&state.db, now).await? {
            let profile = event.profile;
            let Some(who) = inbox::recipient(&state.db, profile).await? else { continue };
            let kind = event.kind.as_str();
            let prefs = &who.preferences;
            let mut channels = prefs.channels(kind);
            if !who.allows(kind) || (who.disabled && kind != "security") {
                channels = Channels { bosh: false, push: false };
            } else if inbox::ROUTINE.contains(&kind) && !prefs.summary_due(event.since, now, state.context.zone()) {
                continue;
            } else if inbox::work_kind(kind) {
                if kind == "new_episodes" && now - event.since < WINDOW {
                    continue;
                }
                let Some(work) = event.subject else { continue };
                let access = state.seer.effective(profile, who.admin).await?.access;
                let already_available = kind == "list_available"
                    && serde_json::from_str::<Vec<Uuid>>(&event.detail)
                        .is_ok_and(|ids| ids.iter().any(|&id| access.sees_library(id)));
                if already_available
                    || !super::library_visible(&access, kind, &event.detail)
                    || (kind == "new_episodes" && !episodes::prepare(state, &access, work, &mut event).await?)
                    || !episodes::playable(&state.catalog.work_summaries(&access, &[work]).await?, &work)
                {
                    channels = Channels { bosh: false, push: false };
                }
            }
            if event.record(&state.db, now, channels).await? {
                changed(state, profile);
            }
        }
        self.deliver(now).await
    }

    async fn deliver(&self, now: i64) -> Result<(), Error> {
        let state = &self.state;
        let Some(push) = state.push.get() else { return Ok(()) };
        let mut reserved = HashMap::new();
        let mut groups = BTreeMap::new();
        for send in delivery::due(&state.db, now).await? {
            // Coalesce held messages for the device. Tests and security
            // events never share a message with another story.
            let individual = if send.urgent || !send.held { send.story.id } else { 0 };
            groups.entry((send.profile, !send.urgent, send.device, individual)).or_insert_with(Vec::new).push(send);
        }
        for ((profile, _, _, _), group) in groups {
            let Some(who) = inbox::recipient(&state.db, profile).await? else { continue };
            let quiet = who.preferences.quiet(now, state.context.zone());
            let mut ready = Vec::new();
            for mut send in group {
                let story = &mut send.story;
                if !who.may_push(story) {
                    send.finish(&state.db, now, &Err(PushError::NotFound)).await?;
                    continue;
                }
                if quiet && !send.urgent {
                    send.hold(&state.db).await?;
                    continue;
                }
                if let Some(id) = story.work() {
                    let access = state.seer.effective(profile, who.admin).await?.access;
                    let mut ids = episodes::ids(&story.kind, &story.detail);
                    ids.push(id);
                    let works = state.catalog.work_summaries(&access, &ids).await?;
                    ids.pop();
                    if !super::library_visible(&access, &story.kind, &story.detail)
                        || !episodes::playable(&works, &id)
                        || !episodes::recount(story, &mut ids, &works)
                        || (story.kind == "new_episodes" && !state.catalog.follows_show(profile, id).await?)
                    {
                        send.finish(&state.db, now, &Err(PushError::NotFound)).await?;
                        continue;
                    }
                }
                ready.push(send);
            }
            let Some(first) = ready.first() else { continue };
            let story = &first.story;
            if story.kind != "test" {
                let allowed = match reserved.get(&story.id) {
                    Some(&allowed) => allowed,
                    None => {
                        let allowed = inbox::reserve(&state.db, profile, now, false).await?;
                        reserved.insert(story.id, allowed);
                        allowed
                    }
                };
                if !allowed {
                    for send in ready {
                        send.hold(&state.db).await?;
                    }
                    continue;
                }
            }
            let language = self.language_of(profile).await;
            let (title, body, link) = if ready.len() == 1 {
                let notice = render(state, story, language, None);
                (notice.title, notice.body, notice.link)
            } else {
                (
                    i18n::t(language, "notifications.pushTitle"),
                    i18n::t_count(language, "notifications.group", ready.len() as u64, &[]),
                    "/notifications".to_owned(),
                )
            };
            let message = serde_json::json!({"kind":story.kind,"title":title,"body":body,"link":link,"profile":profile,
                "tag":format!("notification-{}-{}",profile.simple(),story.id)});
            let result = push.send_story(first, &message).await;
            for send in ready {
                if send.finish(&state.db, now, &result).await? {
                    changed(state, profile);
                }
            }
        }
        Ok(())
    }
}

impl Api {
    pub(crate) async fn check_alerts(&self, had_hardware: &mut bool) -> Result<(), DbError> {
        let state = &self.state;
        let now = state.context.now_ms();
        notifications::alerts::check(&state.db, now, state.connections.health()).await?;
        if let Some(machine) = state.machine.get() {
            let folders = crate::server_numbers::folders(state, machine).await;
            if let Ok(disks) = tokio::task::spawn_blocking(move || playback::machine::disks(&folders)).await
                && !disks.is_empty()
            {
                let low = disks.iter().any(|disk| playback::machine::low(disk.free, disk.total));
                notifications::alerts::incident(&state.db, now, "disk_low", Uuid::nil(), low.then_some(now)).await?;
            }
        }
        if let Some(playback) = state.playback.get() {
            let down = match playback.transcoder() {
                Some(t) => {
                    let hardware = t.info().capabilities.encoders.iter().any(|e| e.hardware);
                    *had_hardware |= hardware;
                    *had_hardware && !hardware
                }
                None => true,
            };
            notifications::alerts::incident(&state.db, now, "transcoder_down", Uuid::nil(), down.then_some(now))
                .await?;
        }
        Ok(())
    }
}
