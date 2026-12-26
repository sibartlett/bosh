//! What follows from where a session was started
//! (playback.md#the-queue): a playlist's, a collection's or a box set's
//! titles after the last of them played, and a show's or a season's
//! episodes.

use std::collections::HashMap;

use catalog::{Access, ListKind, QueueTitle};
use uuid::Uuid;

use super::files::InTurn;
use super::{
    Queue, QueueError, QueueKind, QueueUndo, Queues, SOURCE_SHOWN, Source, SourceKind, SourceRef, Takeover, queueable,
    today,
};
use crate::sessions::Playback;

/// Titles asked for at once at most.
const PAGE_AT_MOST: usize = 500;

/// What a title is played from, with its title.
#[derive(Debug, Clone)]
pub(crate) struct StartedFrom {
    pub source: SourceRef,
    pub title: String,
    /// The request named it; else it's the show of the episode played.
    pub named: bool,
}

impl Queue {
    /// Its source once `takeover` plays; `carries_on`, the title that played
    /// (another quality, a reload), or the one an extra interrupted.
    ///
    /// A title played from somewhere named (Play on another page) changes it.
    /// One nothing is named for keeps it as it carries on or plays an entry,
    /// and an extra or a trailer only interrupts it; else an episode's is its
    /// show, unless Play shuffled sent it, and a film has none. Up next stays.
    pub(super) fn starts_from(&mut self, takeover: &mut Takeover, carries_on: bool) {
        let from = takeover.from.take();
        let keeps = if takeover.entry.is_some() {
            // An entry of a queue that's gone (forgotten, a restart) starts afresh.
            self.now.is_some()
        } else {
            (carries_on || takeover.extra) && !from.as_ref().is_some_and(|from| from.named)
        };
        // What plays on while Play shuffled's first title is on its way leaves it to come.
        let leads = !takeover.extra && self.leads == Some(takeover.work);
        if leads || !keeps {
            self.leads = None;
        }
        if keeps {
            return;
        }
        self.source = from.filter(|from| from.named || !leads).map(|from| Source {
            kind: from.source.kind,
            id: from.source.id,
            title: from.title,
            last: Some((takeover.work, from.source.at)),
            last_with: Vec::new(),
            last_since: takeover.at_ms,
            shown: Vec::new(),
            shown_at: Vec::new(),
        });
    }
}

impl Queues {
    /// Play shuffled's change `undo` is for `first`, of `kind`, sent to play now.
    pub(super) fn led_by(&mut self, undo: &QueueUndo, kind: Option<QueueKind>, first: Uuid) {
        let changed = |q: &&mut Queue| Some(q.kind) == kind && undo.0.iter().any(|change| change.key == q.key);
        if let Some(queue) = self.all.iter_mut().find(changed) {
            queue.leads = Some(first);
        }
    }
}

impl Playback {
    /// The next titles of `source` after its last played, as `access` sees
    /// them: those already in the queue skipped, and those in the file of
    /// the one before them; [`SOURCE_SHOWN`] at most.
    pub(super) async fn source_next(
        &self,
        profile: Uuid,
        access: &Access,
        source: &Source,
        queued: &[Uuid],
    ) -> Result<Vec<(usize, QueueTitle)>, QueueError> {
        let kind = match source.kind {
            SourceKind::Show => return self.show_next(profile, access, source, queued).await,
            SourceKind::Playlist => ListKind::Playlist,
            SourceKind::BoxSet => ListKind::BoxSet,
            SourceKind::Collection => ListKind::Collection,
        };
        let Some(items) = self.inner_catalog().list_items(access, profile, kind, source.id).await? else {
            return Ok(Vec::new());
        };
        // After where the last played is, else its first place in it. An
        // episode played for a whole show in it stands at the show's place,
        // whichever of its episodes stands there now (playback.md#the-queue).
        let show_of_last = match source.last {
            Some((work, at)) if at.is_none_or(|at| items.works.get(at) != Some(&work)) => {
                let titles = self.inner_catalog().queue_titles(access, &[work]).await?;
                titles.into_iter().find(|t| t.id == work).and_then(|t| t.show_id)
            }
            _ => None,
        };
        // Where it was played, as itself or for its whole show; else its
        // own place wherever it is now, else its show's.
        let own = |at: &usize, work: Uuid| items.works.get(*at) == Some(&work);
        let show = |at: &usize| show_of_last.is_some_and(|show| items.listed.get(*at) == Some(&show));
        let at = source.last.and_then(|(work, at)| {
            at.filter(|at| own(at, work))
                .or_else(|| at.filter(show))
                .or_else(|| (0..items.works.len()).find(|at| own(at, work)))
                .or_else(|| (0..items.works.len()).find(show))
        });
        let after = at.map_or(0, |at| at + 1);
        let last_with = at.map(|_| source.last_with.clone()).unwrap_or_default();
        let steps: Vec<(usize, Uuid)> = items.works.iter().copied().enumerate().skip(after).collect();
        self.next_of(access, &steps, last_with, queued).await
    }

    /// A show source's next episodes (catalog.md#next-up) after the last of
    /// its episodes played and when it began, as `access` sees
    /// them: from a special, the next special; from one being seen again,
    /// on in order; else its next unwatched. Worked out when it's reached, so an episode added by
    /// hand and played has moved it on; those in `queued` are passed over.
    /// From none of its episodes, the show's place, else its first.
    async fn show_next(
        &self,
        profile: Uuid,
        access: &Access,
        source: &Source,
        queued: &[Uuid],
    ) -> Result<Vec<(usize, QueueTitle)>, QueueError> {
        let episodes = self.inner_catalog().show_episodes(access, profile, source.id).await?;
        let from = source.last.and_then(|(work, _)| {
            let at = episodes.iter().position(|e| e.id == work)?;
            Some((at, seen_again(&episodes[at], source.last_since)))
        });
        let last_with = from.map(|_| source.last_with.clone()).unwrap_or_default();
        let found = catalog::following(&episodes, from);
        let steps: Vec<(usize, Uuid)> = found.into_iter().map(|at| (at, episodes[at].id)).collect();
        self.next_of(access, &steps, last_with, queued).await
    }

    /// The first [`SOURCE_SHOWN`] of `steps`, each a title and its place in
    /// the source, that play after a title whose file holds `last_with` too:
    /// those `queued` left out, though what's right after one of them is
    /// still after it.
    async fn next_of(
        &self,
        access: &Access,
        steps: &[(usize, Uuid)],
        last_with: Vec<Uuid>,
        queued: &[Uuid],
    ) -> Result<Vec<(usize, QueueTitle)>, QueueError> {
        let today = today(self.inner_context());
        let mut turn = InTurn::after(last_with);
        let mut next = Vec::new();
        // In pages, as some may not be queueable (an extra in a
        // collection, a show with nothing left), each larger than the last,
        // as Up next can hold hundreds of them.
        let (mut rest, mut size) = (steps, SOURCE_SHOWN * 4);
        while !rest.is_empty() && next.len() < SOURCE_SHOWN {
            let (page, after) = rest.split_at(size.min(rest.len()));
            (rest, size) = (after, (size * 4).min(PAGE_AT_MOST));
            let works: Vec<Uuid> = page.iter().map(|(_, w)| *w).collect();
            let titles = self.inner_catalog().queue_titles(access, &works).await?;
            let titles: HashMap<Uuid, QueueTitle> =
                titles.into_iter().filter(|t| queueable(t, &today)).map(|t| (t.id, t)).collect();
            let together = self.inner_catalog().always_play_with(access, &works).await?;
            for (at, work) in page {
                if let Some(title) = titles.get(work)
                    && turn.plays(&together, *work)
                    && !queued.contains(work)
                {
                    next.push((*at, title.clone()));
                }
            }
        }
        next.truncate(SOURCE_SHOWN);
        Ok(next)
    }

    /// The episodes a show or a season adds to a queue, as `access` sees
    /// them: a show, what its Play plays, or with `whole` (Play shuffled)
    /// all its episodes; a season, its episodes. Those with a copy here, in
    /// order (a double episode once). `None` for a work that's neither.
    pub(super) async fn episodes_added(
        &self,
        profile: Uuid,
        access: &Access,
        title: &QueueTitle,
        whole: bool,
    ) -> Result<Option<Vec<Uuid>>, QueueError> {
        let catalog = self.inner_catalog();
        match title.kind.as_str() {
            "show" => {
                let episodes = catalog.show_episodes(access, profile, title.id).await?;
                if whole {
                    return Ok(Some(episodes.into_iter().filter(|e| e.playable()).map(|e| e.id).collect()));
                }
                Ok(Some(catalog::show_next(&episodes).map(|next| next.episode.id).into_iter().collect()))
            }
            "season" => {
                let Some(show) = catalog.show_of_season(title.id).await? else { return Ok(Some(Vec::new())) };
                let episodes = catalog.show_episodes(access, profile, show.0).await?;
                Ok(Some(episodes.into_iter().filter(|e| e.season == show.1 && e.playable()).map(|e| e.id).collect()))
            }
            _ => Ok(None),
        }
    }
}

/// Whether `episode`, which began to play at `since`, is being seen
/// again: seen more than once, a place kept since it was seen, or seen
/// before this play began (its first minute keeps no place).
fn seen_again(episode: &catalog::ShowEpisode, since: i64) -> bool {
    episode.times_watched > 1
        || (episode.watched && (episode.resume.is_some() || episode.last_watched.is_some_and(|at| at < since)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_episode_seen_before_its_play_began_is_seen_again_from_the_start() {
        let seen = |times: i64, at: i64| catalog::ShowEpisode {
            watched: true,
            times_watched: times,
            last_watched: Some(at),
            ..catalog::ShowEpisode::default()
        };
        // Its first minute: no place yet, but seen before the play began.
        assert!(seen_again(&seen(1, 100), 200));
        // Seen for the first time in this play: not again.
        assert!(!seen_again(&seen(1, 300), 200));
        assert!(!seen_again(&catalog::ShowEpisode::default(), 200));
        // Seen again to its end.
        assert!(seen_again(&seen(2, 300), 200));
    }
}
