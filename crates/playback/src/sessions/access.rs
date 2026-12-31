//! A profile's limits as they are now (accounts.md#limits): read again as
//! a session starts, waiting for a change being made, and again for what
//! plays when they change.

use std::sync::PoisonError;
use std::time::Duration;

use catalog::CatalogError;
use uuid::Uuid;

use super::registering::NotHeld;
use super::{PlayError, PlayRequest, Playback, Played, Session, Unplayable, Who};
use crate::limits_changes::{LimitsChange, LimitsChanging};

/// What a profile's limits let it reach now, read again as each session
/// starts: the limits a play request carries were read before it, and may
/// have changed since (accounts.md#limits). The API gives it from the
/// limits part as it's given playback (`Api::with_playback`); without it, a
/// request's limits are all there is.
pub trait LimitsNow: Send + Sync + 'static {
    /// `profile`'s access now; an error when it can't be read, which ends
    /// the session rather than let it play past its limits.
    fn access<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<catalog::Access, String>> + Send + 'a>>;
}

/// The profile's limits couldn't be read, and why.
pub(crate) struct LimitsUnread(pub(crate) String);

impl LimitsUnread {
    /// A play refused for it: its own reason, not the catalog's.
    pub(super) fn refused(self) -> PlayError {
        PlayError::Unavailable(Unplayable::LimitsUnreadable)
    }
}

/// How long a play still waits for changes to limits being made: until
/// [`LIMITS_WAIT`] after it first waits.
#[derive(Default)]
pub(super) struct LimitsWait(std::sync::Mutex<Option<tokio::time::Instant>>);

impl LimitsWait {
    fn until(&self) -> tokio::time::Instant {
        *self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(|| tokio::time::sleep(LIMITS_WAIT).deadline())
    }
}

/// When a play read its profile's limits, and its work's libraries: a
/// change since that may touch it has them read again.
#[derive(Clone, Copy)]
pub(super) struct Mark<'a> {
    pub(super) at: u64,
    pub(super) libraries: Option<&'a [Uuid]>,
}

/// Why a started session wasn't held within its profile's limits.
pub(super) enum NotWithin {
    /// The limits read again don't reach its copy: the copies of its work
    /// they do reach, to try instead.
    Refused(Vec<Uuid>),
    Fail(PlayError),
}

impl From<PlayError> for NotWithin {
    fn from(err: PlayError) -> Self {
        Self::Fail(err)
    }
}

/// Times a play reads its profile's limits while they keep changing,
/// before its session is held as it is and checked once it runs.
const LIMITS_READ_AT_MOST: usize = 3;

/// How long a play waits for a change to limits or ratings being made,
/// one that may touch it, to be made before it reads its limits.
const LIMITS_WAIT: Duration = Duration::from_secs(5);

impl Playback {
    pub(crate) fn limits_are_read(&self) -> bool {
        self.inner.limits.get().is_some()
    }

    pub(crate) async fn limits_now_of(&self, profile: Uuid) -> Result<Option<catalog::Access>, LimitsUnread> {
        self.limits_now(profile).await
    }

    /// Holds the started session once the profile's limits, read again
    /// now, still let it play: they may have changed since the request's
    /// were read (accounts.md#limits). They're read before the session
    /// replaces the device's, so a play they refuse ends nothing. A change
    /// that may touch it ([`Playback::limits_changing`]), being made as
    /// they're read or made after and before the session is held, has them
    /// read again, once one being made is made (waiting at most
    /// [`LIMITS_WAIT`]); one made after finds the session running and ends
    /// it, as limits changed do. So no play slips through a change. A copy
    /// they no longer reach is refused, with the copies they do, which are
    /// tried instead; with none, it answers as a work that isn't there.
    /// Limits that keep changing as it starts ([`LIMITS_READ_AT_MOST`]
    /// times) are read once more, and the session held as it is and
    /// checked again once it runs: only a change in that last moment then
    /// ends the device's session for a play refused.
    pub(super) async fn register_within_limits(
        &self,
        who: Who,
        request: &PlayRequest,
        work: Uuid,
        mut session: Session,
        from: &Option<crate::queue::StartedFrom>,
        waits: &LimitsWait,
    ) -> Result<Played, NotWithin> {
        // The work's libraries, which ratings written there may touch;
        // `None`, any library's may.
        let mut libraries = self.libraries_of(work).await;
        let mut read = 0;
        loop {
            self.limits_settle(who.profile, libraries.as_deref(), waits).await;
            let seen = self.state().limits_changes.mark();
            // Read again after the mark: a change since that adds the work
            // to a library is then either seen here or told after it.
            libraries = self.libraries_of(work).await;
            // Unreadable, they refuse it; dropping it releases its conversion.
            let access = self.limits_now(who.profile).await.map_err(LimitsUnread::refused)?;
            // As the copy's work now: the work asked for may have been
            // merged into another meanwhile. A catalog that can't be read
            // leaves it to play, as for sessions already running.
            if let Some(access) = access {
                match self.reaches_else(&access, work, session.copy).await {
                    Ok(None) => {}
                    Ok(Some(others)) => {
                        if let Some(job) = session.conversion.take() {
                            job.refused().await;
                        }
                        return Err(NotWithin::Refused(others));
                    }
                    Err(err) => {
                        tracing::warn!(%work, "a session can't be checked against its limits: {err}");
                    }
                }
            }
            // Limits that keep changing as it starts: the last time, it's
            // held as it is, then checked once it runs.
            let last = read == LIMITS_READ_AT_MOST;
            let mark = (!last).then_some(Mark { at: seen, libraries: libraries.as_deref() });
            match self.register(who, request, session, from.clone(), mark).await {
                Ok(played) => {
                    if last {
                        self.still_allowed(who, work, &played).await?;
                    }
                    return Ok(played);
                }
                // Its jobs were ended.
                Err(NotHeld::Refused(err)) => return Err(err.into()),
                Err(NotHeld::LimitsChanged(again)) => session = *again,
            }
            read += 1;
        }
    }

    /// The libraries `work` is in, with its season's and show's, for which
    /// changes to ratings and labels touch its play; `None` where they
    /// can't be read.
    async fn libraries_of(&self, work: Uuid) -> Option<Vec<Uuid>> {
        match self.inner.catalog.libraries_seen_by(work).await {
            Ok(libraries) if !libraries.is_empty() => Some(libraries),
            Ok(_) => None,
            Err(err) => {
                tracing::debug!(%work, "a work's libraries can't be read: {err}");
                None
            }
        }
    }

    /// Waits, as `waits` lets it ([`LIMITS_WAIT`] in all for a play), for
    /// the changes being made that may touch `profile`'s play of a work in
    /// `libraries` to be made, so its limits are read as they'll be.
    async fn limits_settle(&self, profile: Uuid, libraries: Option<&[Uuid]>, waits: &LimitsWait) {
        if !self.state().limits_changes.changing(profile, libraries) {
            return;
        }
        let until = waits.until();
        let settled = async {
            loop {
                let settled = self.inner.limits_settled.notified();
                if !self.state().limits_changes.changing(profile, libraries) {
                    return;
                }
                settled.await;
            }
        };
        // Not made in time: read as they are, then held and checked again.
        let _ = tokio::time::timeout_at(until, settled).await;
    }

    /// Whether the session just started still plays within the profile's
    /// limits as they are now; one that no longer may is ended. For limits
    /// that kept changing as it started ([`Self::register_within_limits`]).
    async fn still_allowed(&self, who: Who, work: Uuid, played: &Played) -> Result<(), PlayError> {
        let access = match self.limits_now(who.profile).await {
            Ok(Some(access)) => access,
            Ok(None) => return Ok(()),
            Err(unread) => {
                self.discard(who.profile, played.session).await;
                return Err(unread.refused());
            }
        };
        match self.reaches(&access, work, played.copy).await {
            Ok(false) => {
                self.discard(who.profile, played.session).await;
                Err(PlayError::NotFound)
            }
            Ok(true) => Ok(()),
            Err(err) => {
                tracing::warn!(session = %played.session, %work, "a session can't be checked against its limits: {err}");
                Ok(())
            }
        }
    }

    /// The profile's access as its limits are now, where the limits are
    /// read again ([`Playback::set_limits`]) and hold it to anything; an
    /// error when they can't be read, which refuses the play.
    pub(super) async fn limits_now(&self, profile: Uuid) -> Result<Option<catalog::Access>, LimitsUnread> {
        let Some(limits) = self.inner.limits.get() else { return Ok(None) };
        match limits.access(profile).await {
            Ok(access) if access.is_everything() => Ok(None),
            Ok(access) => Ok(Some(access)),
            Err(err) => {
                tracing::warn!(%profile, "a profile's limits can't be read to play: {err}");
                Err(LimitsUnread(err))
            }
        }
    }

    /// Tells that limits, labels or ratings are about to change, before
    /// anything is written: a play that may be touched
    /// ([`LimitsChange::touches`]) and reads its profile's limits before
    /// the change is made reads them again before its session replaces the
    /// device's. The change counts as made once what this gives is dropped,
    /// after it's written; what plays is then checked against it
    /// ([`Playback::end_unseen`]).
    pub fn limits_changing(&self, change: LimitsChange) -> LimitsChanging {
        let id = self.state().limits_changes.start(change.clone());
        LimitsChanging { playback: self.clone(), id, change }
    }

    /// A change made all at once: [`Playback::limits_changing`], ended now.
    pub fn limits_changed(&self, change: LimitsChange) {
        drop(self.limits_changing(change));
    }

    /// Ends change `id` ([`LimitsChanging`]'s drop).
    pub(crate) fn limits_changed_now(&self, id: u64) {
        self.state().limits_changes.end(id);
        self.inner.limits_settled.notify_waiters();
    }

    /// The profiles with a session that limits changed would end, or
    /// whose files being sent they'd stop: playing now, or ended and not
    /// cut off, forgotten or not while a file of theirs is still being sent
    /// ([`Playback::end_unseen`]).
    pub fn profiles_to_check(&self) -> Vec<Uuid> {
        let state = self.state();
        let mut profiles: Vec<Uuid> = state
            .sessions
            .values()
            .filter(|s| !*s.cut.borrow())
            .map(|s| s.profile)
            .chain(state.sending.iter().filter(|s| s.running()).map(|s| s.profile))
            .collect();
        profiles.sort_unstable();
        profiles.dedup();
        profiles
    }

    /// Ends `profile`'s sessions whose copy `access` no longer reaches, as
    /// a copy of the work it's one of now (a work merged into another is
    /// read as that one), writing their progress, and stops their files
    /// being sent: limits changed apply to what plays now as well
    /// (accounts.md#limits). Sessions ended already, and those forgotten
    /// whose files are still being sent, have their files stopped too. A session that can't be checked (the
    /// catalog busy) is left to play. How many ended.
    pub async fn end_unseen(&self, profile: Uuid, access: &catalog::Access) -> usize {
        // What its queues hold that it no longer sees is hidden at once,
        // and what it sees again shown.
        self.queues_unseen(profile, access).await;
        if access.is_everything() {
            return 0;
        }
        // Those ended already too, until they're forgotten: a file of
        // theirs may still be being sent.
        let sessions: Vec<(Uuid, Uuid, Uuid)> = {
            let state = self.state();
            state
                .sessions
                .values()
                .filter(|s| s.profile == profile && !*s.cut.borrow())
                .map(|s| (s.id, s.work, s.copy))
                .collect()
        };
        // And files still being sent of those forgotten.
        let sending: Vec<(Uuid, Uuid)> = {
            let state = self.state();
            let mut sending: Vec<(Uuid, Uuid)> = state
                .sending
                .iter()
                .filter(|s| s.profile == profile && s.running())
                .map(|s| (s.work, s.copy))
                .collect();
            sending.sort_unstable();
            sending.dedup();
            sending
        };
        let mut unseen = Vec::new();
        for (id, work, copy) in sessions {
            match self.reaches(access, work, copy).await {
                Ok(false) => unseen.push(id),
                Ok(true) => {}
                Err(err) => {
                    tracing::warn!(session = %id, "a session can't be checked against its profile's limits: {err}");
                }
            }
        }
        let mut unseen_sent = Vec::new();
        for (work, copy) in sending {
            match self.reaches(access, work, copy).await {
                Ok(false) => unseen_sent.push(copy),
                Ok(true) => {}
                Err(err) => {
                    tracing::warn!(%copy, "a file being sent can't be checked against its profile's limits: {err}");
                }
            }
        }
        self.cut_short(
            |s| unseen.contains(&s.id),
            |s| unseen.contains(&s.id) || (s.profile == profile && unseen_sent.contains(&s.copy)),
        )
    }

    /// Whether `access` reaches `copy` of `work`, as a copy of the work
    /// it's one of now: a session's work may have been merged into another
    /// since. A copy gone (a scan regrouped its files) goes by `work`, if
    /// that's still there; with both gone, it isn't known to be out of
    /// reach.
    async fn reaches(&self, access: &catalog::Access, work: Uuid, copy: Uuid) -> Result<bool, CatalogError> {
        Ok(self.reaches_else(access, work, copy).await?.is_none())
    }

    /// [`Playback::reaches`], and where `access` doesn't reach `copy`, the
    /// copies of its work that it does: `None` where it reaches `copy`.
    async fn reaches_else(
        &self,
        access: &catalog::Access,
        work: Uuid,
        copy: Uuid,
    ) -> Result<Option<Vec<Uuid>>, CatalogError> {
        let catalog = &self.inner.catalog;
        let Some(now) = catalog.work_of_copy(copy).await? else {
            if catalog.work_to_play(&catalog::Access::everything(), work).await?.is_none() {
                return Ok(None);
            }
            return Ok(match catalog.work_to_play(access, work).await? {
                Some(_) => None,
                None => Some(Vec::new()),
            });
        };
        Ok(match catalog.work_to_play(access, now).await? {
            Some(w) if w.copies.iter().any(|c| c.id == copy) => None,
            Some(w) => Some(w.copies.iter().map(|c| c.id).collect()),
            None => Some(Vec::new()),
        })
    }
}
