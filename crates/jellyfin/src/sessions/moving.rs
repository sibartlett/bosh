//! What follows a title sent to an app, in the app's own queue
//! (playback.md#the-queue).

use std::sync::atomic::Ordering;

use targets::Command;
use uuid::Uuid;

use super::AppTarget;
use crate::Inner;

/// `command` with the queue it moves to `app` (`queue_from`) as the titles
/// that follow, for the app keeps its own; and that queue, to be let go once
/// the app is sent it. One of another profile's stays where it is, as one
/// that can't be read does: the title goes alone.
pub(super) async fn with_queue(
    inner: &Inner,
    app: &AppTarget,
    mut command: Command,
) -> (Command, Option<playback::Moving>) {
    let Command::Play { work, queue_from: Some(session), then: then @ None, .. } = &mut command else {
        return (command, None);
    };
    match inner.playback.queue_moving(*session, app.who.profile, *work).await {
        Ok(Some(moving)) => {
            *then = Some(moving.works.clone());
            (command, Some(moving))
        }
        Ok(None) => (command, None),
        Err(err) => {
            tracing::warn!("a queue moving to a Jellyfin app can't be read: {err}");
            (command, None)
        }
    }
}

/// `works` as `app`'s own queue takes them, within its profile's limits;
/// none where they can't be: the title they follow plays all the same.
pub(super) async fn titles_after(inner: &Inner, app: &AppTarget, works: &[Uuid]) -> Vec<Uuid> {
    let profile = app.who.profile;
    let Ok(limits) = inner.seer.effective(profile, app.admin.load(Ordering::Relaxed)).await else { return Vec::new() };
    inner.playback.queue_titles(profile, limits.access, works).await.unwrap_or_else(|err| {
        tracing::debug!("titles after the one played aren't sent to a Jellyfin app: {err}");
        Vec::new()
    })
}
