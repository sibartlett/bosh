//! What follows a title sent to an app, in the app's own queue
//! (playback.md#the-queue).

use std::sync::atomic::Ordering;

use playback::{Moving, Playback};
use targets::Command;
use uuid::Uuid;

use super::{AppTarget, lock};
use crate::Inner;

/// The titles that follow what `command` plays on `app`, for the app keeps
/// its own queue: those it names, or the queue it moves there
/// (`queue_from`), within the profile's limits. And that queue, to be let go
/// once the app plays. One of another profile's stays where it is, as one
/// that can't be read does: the title goes alone.
pub(super) async fn following(inner: &Inner, app: &AppTarget, command: &Command) -> (Vec<Uuid>, Option<Moving>) {
    let Command::Play { work, queue_from, then, .. } = command else { return (Vec::new(), None) };
    let profile = app.who.profile;
    let moving = match queue_from {
        Some(session) if then.is_none() => inner.playback.queue_moving(*session, profile, *work).await,
        _ => Ok(None),
    };
    let moving = moving.unwrap_or_else(|err| {
        tracing::warn!("a queue moving to a Jellyfin app can't be read: {err}");
        None
    });
    let works = then.as_ref().or(moving.as_ref().map(|moving| &moving.works));
    let Some(works) = works.filter(|works| !works.is_empty()) else { return (Vec::new(), moving) };
    let Ok(limits) = inner.seer.effective(profile, app.admin.load(Ordering::Relaxed)).await else {
        return (Vec::new(), None);
    };
    match inner.playback.queue_titles(profile, limits.access, works).await {
        Ok(titles) => (titles, moving),
        Err(err) => {
            tracing::debug!("titles after the one played aren't sent to a Jellyfin app: {err}");
            (Vec::new(), None)
        }
    }
}

impl AppTarget {
    /// It's sent a title, and `moving` with it, if it has a queue.
    pub(super) fn sending(&self, moving: Option<Moving>) {
        *lock(&self.moving) = moving;
    }

    /// It, or its cast receiver, began `work`: the queue it was sent with
    /// that isn't the other player's any more. Another start leaves it: one
    /// under way as it was sent may be said after.
    pub(super) fn began(&self, playback: &Playback, work: Uuid) {
        if let Some(moving) = lock(&self.moving).take_if(|moving| moving.with == work) {
            playback.queue_moved(&moving);
        }
    }
}
