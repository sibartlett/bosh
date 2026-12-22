//! Turn committed events into stories, then try the due deliveries.
//! All database locks are released before contacting a push service.
use super::{changed, episodes, render};
use crate::Api;
use db::DbError;
use notifications::{
    alerts,
    delivery::{self, Outcome},
    inbox::{self, Channels, WINDOW},
};
use playback::machine::{Disk, Kept};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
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
            if !(who.allows(kind) || kind == inbox::SUPERSEDED) || (who.disabled && kind != "security") {
                channels = Channels::default();
            } else if inbox::ROUTINE.contains(&kind) {
                if !prefs.summary_due(event.since, now, state.context.zone()) {
                    continue;
                }
                if kind == "scan_problems" && !inbox::scan_problems(&state.db).await? {
                    event.discard(&state.db).await?;
                    continue;
                }
            } else if inbox::work_kind(kind) {
                if kind == "new_episodes" && now - event.since < WINDOW {
                    continue;
                }
                let Some(work) = event.subject else { continue };
                let access = state.seer.effective(profile, who.admin).await?.access;
                let already_available = matches!(kind, "list_available" | inbox::SUPERSEDED)
                    && serde_json::from_str::<Vec<Uuid>>(&event.detail)
                        .is_ok_and(|ids| ids.iter().any(|&id| access.sees_library(id)));
                if already_available
                    || !super::library_visible(&access, kind, &event.detail)
                    || (kind == "new_episodes" && !episodes::prepare(state, &access, work, &mut event).await?)
                    || !episodes::playable(&state.catalog.work_summaries(&access, &[work]).await?, &work)
                {
                    channels = Channels::default();
                } else if event.kind == inbox::SUPERSEDED
                    || (event.kind == "new_episodes"
                        && inbox::told_available(&state.db, profile, work, event.first).await?)
                {
                    event.told_already(&state.db, now).await?;
                    continue;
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

        let mut reserved = HashMap::new();
        // The reserved stories that went to at least one channel.
        let mut went = HashSet::new();
        let mut groups = BTreeMap::new();
        for send in delivery::due(&state.db, now).await? {
            if send.service == "push" && state.push.get().is_none() {
                continue;
            }
            // Coalesce held messages for the device. Tests and security
            // events never share a message with another story.
            let individual = if send.urgent || !send.held { send.story.id } else { 0 };
            groups
                .entry((send.profile, !send.urgent, send.device, send.service.clone(), send.shared, individual))
                .or_insert_with(Vec::new)
                .push(send);
        }
        for ((profile, _, _, service, shared, _), group) in groups {
            let Some(who) = inbox::recipient(&state.db, profile).await? else { continue };
            let quiet = who.preferences.quiet(now, state.context.zone());
            let mut ready = Vec::new();
            for mut send in group {
                let story = &mut send.story;
                if !shared && !who.may_send(story, &service) {
                    send.finish(&state.db, now, Outcome::Dropped).await?;
                    continue;
                }
                if !shared && quiet && !send.urgent {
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
                        send.finish(&state.db, now, Outcome::Dropped).await?;
                        continue;
                    }
                }
                ready.push(send);
            }
            let Some(first) = ready.first() else { continue };
            let story = &first.story;
            if story.kind != "test" {
                let allowed = if shared {
                    notifications::routes::reserve(&state.db, &service, now, false).await?
                } else {
                    match reserved.get(&story.id) {
                        Some(&(_, allowed)) => allowed,
                        None => {
                            let allowed = inbox::reserve(&state.db, profile, now, false).await?;
                            reserved.insert(story.id, (profile, allowed));
                            allowed
                        }
                    }
                };
                // Security goes at once, whatever else was sent this hour.
                if !allowed && story.kind != "security" {
                    for send in ready {
                        send.hold(&state.db).await?;
                    }
                    continue;
                }
            }
            // A shared destination is no one's own.
            let language =
                if shared { crate::language::server_language(state).await } else { self.language_of(profile).await };
            let (title, body, link) = if ready.len() == 1 {
                let notice = render(state, story, language, &who.preferences.zone(state.context.zone()), None);
                (notice.title, notice.body, notice.link)
            } else {
                (
                    i18n::t(language, "notifications.pushTitle"),
                    i18n::t_count(language, "notifications.group", ready.len() as u64, &[]),
                    "/notifications".to_owned(),
                )
            };
            let outcome = if service == "push" {
                let Some(push) = state.push.get() else { continue };
                let message = serde_json::json!({"kind":story.kind,"title":title,"body":body,"link":link,"profile":profile,
                "tag":format!("notification-{}-{}",profile.simple(),story.id)});
                push.send_story(first, &message).await.into()
            } else {
                let owner = (!shared).then_some(profile);
                super::services::deliver(
                    state,
                    owner,
                    &service,
                    super::services::Source::Queued(story),
                    language,
                    title,
                    body,
                )
                .await?
            };
            if !matches!(outcome, Outcome::Later(_)) {
                went.insert(story.id);
            } else if shared && story.kind != "test" {
                notifications::routes::give_back(&state.db, &service, now).await?;
            }
            for send in ready {
                if send.finish(&state.db, now, outcome).await? {
                    changed(state, profile);
                }
            }
        }
        for (story, (profile, allowed)) in reserved {
            if allowed && !went.contains(&story) {
                inbox::give_back(&state.db, profile, now).await?;
            }
        }
        Ok(())
    }
}

/// A server still starting has no transcoder yet: not a failure for this long.
const TRANSCODER_STARTS_WITHIN: i64 = 2 * 60 * 1000;
/// How long a pass waits for the disks: a share that stopped answering can
/// hold a look at them for hours, and everything else goes on.
const DISKS_WITHIN: Duration = Duration::from_secs(5);
/// What a look that took longer than this found is too old to tell.
const DISKS_FRESH: i64 = 2 * 60 * 1000;
/// What a transcoder that lost its hardware encoder is an incident of,
/// apart from one that's down (nil): either can clear without the other.
const ENCODER: Uuid = Uuid::from_u128(1);

/// Each folder's look at its disk under way, and when it began.
type Looks = HashMap<PathBuf, (i64, tokio::task::JoinHandle<Vec<Disk>>)>;

/// Whether a disk `folders` are on is short of room: `None` while none is
/// but one can't be read yet. Each folder is looked at apart, so a share
/// that hangs keeps only its own disk's figures.
async fn low_disk(looks: &mut Looks, folders: Vec<(Kept, Option<String>, PathBuf)>, now: i64) -> Option<bool> {
    looks.retain(|path, _| folders.iter().any(|(_, _, folder)| folder == path));
    for folder in folders {
        looks.entry(folder.2.clone()).or_insert_with(|| {
            (now, tokio::task::spawn_blocking(move || playback::machine::disks(std::slice::from_ref(&folder))))
        });
    }
    let looked = looks.iter_mut().map(async |(path, (began, look))| {
        let disks = tokio::time::timeout(DISKS_WITHIN, look).await.ok()?;
        Some((path.clone(), *began, disks.unwrap_or_default()))
    });
    let (mut low, mut read, mut done) = (false, false, Vec::new());
    for (path, began, disks) in futures_util::future::join_all(looked).await.into_iter().flatten() {
        done.push(path);
        if now - began <= DISKS_FRESH {
            read = true;
            low |= disks.iter().any(|disk| playback::machine::low(disk.free, disk.total));
        }
    }
    let all = looks.len() == done.len();
    for path in done {
        looks.remove(&path);
    }
    if low { Some(true) } else { (all && read).then_some(false) }
}

/// What the alerts remember from one pass to the next.
#[derive(Default)]
pub(crate) struct Watch {
    /// The first pass, until a transcoder has been seen.
    starting: Option<i64>,
    had_transcoder: bool,
    had_hardware: bool,
    disks: Looks,
}

impl Watch {
    /// Whether having none is a failure, not a server still starting.
    fn should_have_transcoder(&mut self, now: i64) -> bool {
        let starting = *self.starting.get_or_insert(now);
        self.had_transcoder || now - starting >= TRANSCODER_STARTS_WITHIN
    }
}

impl Api {
    pub(crate) async fn check_alerts(&self, watch: &mut Watch) -> Result<(), DbError> {
        let state = &self.state;
        let now = state.context.now_ms();
        alerts::check(&state.db, now, state.connections.health()).await?;
        self.check_transcoder(watch, now).await?;
        let Some(machine) = state.machine.get() else { return Ok(()) };
        let folders = crate::server_numbers::folders(state, machine).await;
        if let Some(low) = low_disk(&mut watch.disks, folders, now).await {
            alerts::watched(&state.db, now, "disk_low", Uuid::nil(), low.then_some(now)).await?;
        }
        Ok(())
    }

    async fn check_transcoder(&self, watch: &mut Watch, now: i64) -> Result<(), DbError> {
        let state = &self.state;
        let Some(playback) = state.playback.get() else { return Ok(()) };
        let Some(transcoder) = playback.transcoder() else {
            if watch.should_have_transcoder(now) {
                alerts::watched(&state.db, now, "transcoder_down", Uuid::nil(), Some(now)).await?;
            }
            return Ok(());
        };
        watch.had_transcoder = true;
        alerts::watched(&state.db, now, "transcoder_down", Uuid::nil(), None).await?;
        let hardware = transcoder.info().capabilities.encoders.iter().any(|e| e.hardware);
        watch.had_hardware |= hardware;
        // One lost before a restart stays an incident, to say it's back, but
        // isn't told daily: the machine may have none now for good.
        if !watch.had_hardware {
            return Ok(());
        }
        alerts::watched(&state.db, now, "transcoder_down", ENCODER, (!hardware).then_some(now)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_still_starting_has_no_transcoder_yet() {
        let mut watch = Watch::default();
        assert!(!watch.should_have_transcoder(5));
        assert!(!watch.should_have_transcoder(4 + TRANSCODER_STARTS_WITHIN));
        assert!(watch.should_have_transcoder(5 + TRANSCODER_STARTS_WITHIN));
        let mut watch = Watch { had_transcoder: true, ..Default::default() };
        assert!(watch.should_have_transcoder(5), "one that was there is missed at once");
    }

    #[tokio::test(start_paused = true)]
    async fn a_share_that_hangs_hides_no_other_disks_room() {
        let folder = |path: &str| (Kept::Library, None, PathBuf::from(path));
        let disk = |free| tokio::spawn(std::future::ready(vec![Disk { free, total: 1 << 40, holds: Vec::new() }]));
        let both = || vec![folder("/data"), folder("/share")];
        let mut looks =
            Looks::from([("/data".into(), (0, disk(1))), ("/share".into(), (0, tokio::spawn(std::future::pending())))]);
        assert_eq!(low_disk(&mut looks, both(), 0).await, Some(true));
        assert!(looks.contains_key(&PathBuf::from("/share")), "still looked at");
        looks.insert("/data".into(), (0, disk(1 << 39)));
        assert_eq!(low_disk(&mut looks, both(), 0).await, None, "the share may be the one that's low");
        // What the share said hours ago is no news.
        looks.insert("/data".into(), (DISKS_FRESH * 9, disk(1 << 39)));
        looks.insert("/share".into(), (0, disk(1)));
        assert_ne!(low_disk(&mut looks, both(), DISKS_FRESH * 9).await, Some(true));
    }
}
