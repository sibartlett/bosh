//! Ending the sessions whose connection goes to another channel: what each
//! is told goes by the channels its profile sees
//! (live.md#taking-over-among-local-viewers).

use std::collections::HashSet;

use uuid::Uuid;

use super::feeds::ChannelRow;
use super::starting::Starting;
use super::tuner::Tuner;
use super::{EndReason, Inner, Session, Viewer};

impl Inner {
    /// The profiles watching `tuner`, or whose channel is still starting on
    /// it, that see `channel`, for [`Inner::end_taken`]: read first, so
    /// nothing waits between deciding to take the connection and ending
    /// who's on it.
    pub(super) async fn who_sees(&self, tuner: &Tuner, channel: &ChannelRow) -> Vec<Uuid> {
        let mut asked = HashSet::new();
        let mut sees = Vec::new();
        // Asked again after each, for one that joins meanwhile.
        let next = |asked: &HashSet<Uuid>| {
            let state = self.state();
            state.viewers_on(tuner.id).find(|v| !asked.contains(&v.profile)).map(|v| (v.profile, v.admin))
        };
        while let Some((profile, admin)) = next(&asked) {
            asked.insert(profile);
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

    /// Ends the sessions on `tuner`, and the starts of those who have none
    /// yet, whose connection goes to `channel`, for the reason `why` makes:
    /// with the channel's name for the profiles in `sees`
    /// ([`Inner::who_sees`]), and none for the rest.
    pub(super) fn end_taken(
        &self,
        tuner: &Tuner,
        channel: &ChannelRow,
        sees: &[Uuid],
        why: impl Fn(Option<String>) -> EndReason,
    ) {
        let on_it = |s: &Session| s.tuner.id == tuner.id;
        let (named, unnamed) = (why(Some(channel.name.clone())), why(None));
        // Those still starting first: one that has its session meanwhile is
        // among the sessions.
        self.take_from_starting(tuner, |j| sees.contains(&j.viewer.profile), &named);
        self.take_from_starting(tuner, |_| true, &unnamed);
        self.end_where(|s| on_it(s) && sees.contains(&s.viewer.profile), &named);
        self.end_where(on_it, &unnamed);
    }

    /// Those of `matches` whose channel is still starting on `tuner` get no
    /// session, for `reason`, which their start answers with.
    pub(super) fn take_from_starting(&self, tuner: &Tuner, matches: impl Fn(&Starting) -> bool, reason: &EndReason) {
        let mut state = self.state();
        for joiner in state.joining.values_mut().filter(|j| j.tuner == tuner.id && j.taken.is_none()) {
            if joiner.viewer.as_ref().is_some_and(&matches) {
                joiner.taken = Some(reason.clone());
            }
        }
    }
}
