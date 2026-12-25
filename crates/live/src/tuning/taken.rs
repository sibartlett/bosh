//! Ending the sessions whose connection goes to another channel: what each
//! is told goes by the channels its profile sees
//! (live.md#taking-over-among-local-viewers).

use std::collections::HashMap;

use uuid::Uuid;

use super::feeds::ChannelRow;
use super::tuner::Tuner;
use super::{EndReason, Inner, Session, Viewer};

impl Inner {
    /// The profiles watching `tuner` that see `channel`, for
    /// [`Inner::end_taken`]: read first, so nothing waits between deciding
    /// to take the connection and ending who's on it.
    pub(super) async fn who_sees(&self, tuner: &Tuner, channel: &ChannelRow) -> Vec<Uuid> {
        let watching: HashMap<Uuid, bool> = {
            let state = self.state();
            let on_it = state.sessions.values().filter(|s| s.tuner.id == tuner.id);
            on_it.map(|s| (s.viewer.profile, s.viewer.admin)).collect()
        };
        let mut sees = Vec::new();
        for (profile, admin) in watching {
            let seeing = match self.allowed.get() {
                Some(allowed) => allowed.seeing(profile).await.unwrap_or_else(|err| {
                    tracing::warn!(%profile, "a profile's Live TV access can't be read: no channel is named to it: {err}");
                    None
                }),
                None => None,
            };
            // An administrator as the session began may not be one now: one
            // has no groups of its own.
            let admin = admin && seeing.as_ref().is_some_and(|s| s.groups.is_none());
            if self.live.names_channel(admin, seeing.as_ref(), channel.id).await {
                sees.push(profile);
            }
        }
        sees
    }

    /// Ends the sessions on `tuner`, which `by` takes over for `channel` on
    /// the device named, where its provider's `limit` is in use.
    pub(super) fn end_taken_over(
        &self,
        tuner: &Tuner,
        channel: &ChannelRow,
        sees: &[Uuid],
        (by, device): (&Viewer, &str),
        limit: u32,
    ) {
        let provider = tuner.state().provider_name.clone();
        self.end_taken(tuner, channel, sees, |channel| EndReason::TakenOver {
            by: by.name.clone(),
            by_profile: by.profile,
            channel,
            device: device.to_owned(),
            provider: provider.clone(),
            limit,
        });
    }

    /// Ends the sessions on `tuner`, whose connection goes to `channel`,
    /// for the reason `why` makes: with the channel's name for the profiles
    /// in `sees` ([`Inner::who_sees`]), and none for the rest.
    pub(super) fn end_taken(
        &self,
        tuner: &Tuner,
        channel: &ChannelRow,
        sees: &[Uuid],
        why: impl Fn(Option<String>) -> EndReason,
    ) {
        let on_it = |s: &Session| s.tuner.id == tuner.id;
        self.end_where(|s| on_it(s) && sees.contains(&s.viewer.profile), &why(Some(channel.name.clone())));
        self.end_where(on_it, &why(None));
    }
}
