//! What follows the first title of a list played shuffled, or in another
//! order than its own (playback.md#the-queue).

use catalog::{Access, QueueTitle};
use uuid::Uuid;

use super::{At, Changer, HeldBy, QueueError, QueueView, Queues, queueable, today};
use crate::sessions::Playback;

/// Titles read to follow one that's about to play.
#[derive(Debug)]
pub struct ToFollow {
    titles: Vec<QueueTitle>,
    /// The device they're added from, by its name.
    device: String,
}

impl Queues {
    /// Whose limits check what `session`, still to take its queue, adds to
    /// it: its profile, that one's access as it started, and the group of the
    /// queue it waits for.
    fn waits_as(&self, session: Uuid) -> Option<(Uuid, Access, Vec<Uuid>)> {
        let (takeover, _) = self.waiting.iter().find(|(takeover, _)| takeover.session == session)?;
        let was = takeover.waited_for.as_ref();
        let queue = was.and_then(|was| self.all.iter().find(|q| q.key == was.key));
        Some((takeover.profile, takeover.access.clone(), queue.map(|q| q.group.clone()).unwrap_or_default()))
    }
}

impl Playback {
    /// `works`, sent to follow the title `session` was started for with
    /// [`Queued::once_plays`](super::Queued::once_plays), read before it takes
    /// its queue, for [`Playback::queue_taken`] to put in as it does.
    pub async fn queue_to_take(&self, session: Uuid, device: &str, works: &[Uuid]) -> Result<ToFollow, QueueError> {
        let now = self.now_elapsed();
        let (profile, access, group) = {
            let mut state = self.queues();
            let found = state.queues.waits_as(session).ok_or(QueueError::NotFound)?;
            state.queues.count_change(found.0, now)?;
            found
        };
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_to_follow(profile, &access, &group, works).await?;
        Ok(ToFollow { titles, device: device.to_owned() })
    }

    /// `session`, started with [`Queued::once_plays`](super::Queued::once_plays),
    /// plays: it takes its queue over, as that is by now, with `then` in it,
    /// as [`Playback::queue_then`] puts them there. In one step: whoever moves
    /// the title on from here, however soon, takes them along. Nobody is told:
    /// that's [`Playback::queue_changed`], for a caller that holds a lock of its
    /// own as it lists what plays.
    pub fn queue_taken(&self, session: Uuid, then: Option<ToFollow>) {
        let context = self.inner_context();
        let mut state = self.queues();
        if !state.queues.plays(session, || context.new_id()) {
            return;
        }
        if let Some(then) = then
            && let Err(err) = self.put_then(&mut state.queues, session, then)
        {
            tracing::debug!("titles after the one played aren't queued: {err}");
        }
    }

    /// The titles sent to follow one played (a list shuffled), as a queue
    /// of `profile`'s takes them within `access`: a whole show as its next
    /// episode, and what can't be queued left out, as nobody picked it by
    /// hand.
    async fn titles_then(
        &self,
        profile: Uuid,
        access: &Access,
        group: &[Uuid],
        works: &[Uuid],
    ) -> Result<Vec<QueueTitle>, QueueError> {
        let today = today(self.inner_context());
        let found = self.inner_catalog().queue_titles(access, works).await?;
        let holds = |work: &Uuid| {
            found
                .iter()
                .any(|t| t.id == *work && (matches!(t.kind.as_str(), "show" | "season") || queueable(t, &today)))
        };
        let works: Vec<Uuid> = works.iter().copied().filter(holds).collect();
        match self.titles_to_add(profile, access, group, &works).await {
            // A show alone, with nothing to play.
            Err(QueueError::NotQueueable) => Ok(Vec::new()),
            titles => titles,
        }
    }

    /// [`Playback::titles_then`]'s titles, for a player that keeps its own
    /// queue.
    pub async fn queue_titles(&self, profile: Uuid, access: Access, works: &[Uuid]) -> Result<Vec<Uuid>, QueueError> {
        Ok(self.titles_then(profile, &access, &[], works).await?.iter().map(|t| t.id).collect())
    }

    /// Puts `works`, sent to follow the title `session` plays, last in its
    /// queue, as [`Playback::titles_then`] takes them, as many as it has
    /// room for. They're what it's played from now: a source it kept (the
    /// same title played again) goes, and so does what's left of the list
    /// before them, though none follow. What was added by hand stays, first.
    /// Only while `session` holds its queue, else [`QueueError::NotFound`]:
    /// another title may play where it is now.
    pub async fn queue_then(&self, session: Uuid, changer: &Changer, works: &[Uuid]) -> Result<QueueView, QueueError> {
        let Changer::Own { device } = changer else { return Err(QueueError::NotAllowed) };
        let (profile, access, group) = self.queue_change_start(session, changer, true)?;
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_to_follow(profile, &access, &group, works).await?;
        self.put_then(&mut self.queues().queues, session, ToFollow { titles, device: device.clone() })?;
        self.queue_changed(session);
        self.queue_within(session, Some(access)).await
    }

    /// [`Playback::titles_then`]'s titles, each file once.
    async fn titles_to_follow(
        &self,
        profile: Uuid,
        access: &Access,
        group: &[Uuid],
        works: &[Uuid],
    ) -> Result<Vec<QueueTitle>, QueueError> {
        let titles = self.titles_then(profile, access, group, works).await?;
        self.each_file_once(access, titles, true).await
    }

    /// Puts `then` last in the queue `session` holds, but for what's in the
    /// file it plays.
    fn put_then(&self, queues: &mut Queues, session: Uuid, then: ToFollow) -> Result<(), QueueError> {
        let ToFollow { mut titles, device: name } = then;
        let queue = queues.of(session).ok_or(QueueError::NotFound)?;
        if queue.held_by == HeldBy::App {
            return Err(QueueError::HeldByApp);
        }
        queue.without_playing(&mut titles, true);
        self.put_titles(queues, session, &name, None, &titles, Some(At::Then)).map(drop)
    }
}
