//! Titles Radarr or Sonarr is having a fresh look at before they're looked
//! for (automation.md#phase-7-requests-through-radarr-and-sonarr, "Asking
//! again"): a file deleted outside it is still its own until it rescans the
//! title, and it looks for nothing it has. The search is kept with the title
//! (`automation_titles`), so a restart doesn't lose it, and sent once the
//! rescan has finished, failed, or taken [`RESCAN_AT_MOST`].

use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use automation_api::{CommandId, EpisodeState, Fulfiller, FulfillerError, Kind, Part, Title, TitleId};
use catalog::Asked;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Automation, AutomationError};

/// How long a rescan is waited for before the title is looked for all the
/// same.
pub const RESCAN_AT_MOST: Duration = Duration::from_secs(10 * 60);
/// How long after that a search the service can't take now is tried again.
const SEARCH_AT_MOST_MS: i64 = 60 * 60_000;
/// Why a want failed that the service never took the search for: it goes on
/// saying it has the file it had.
pub(crate) const NOT_SEARCHED: &str = "not_searched";
/// How long the service has to say whether it's done: reads of the other
/// connections wait meanwhile.
const LOOK_AT_MOST: Duration = Duration::from_secs(10);

/// A title's rescan, and what waits for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rescan {
    /// The service's command.
    pub command: CommandId,
    /// When it's waited for no longer, in milliseconds since 1970.
    pub until: i64,
    /// The episodes the service had a file of that aren't here; none for a
    /// movie.
    pub had: BTreeSet<(u32, u32)>,
    /// What's looked for then: the movie or whole show, seasons, episodes.
    whole: bool,
    seasons: BTreeSet<u32>,
    episodes: BTreeSet<(u32, u32)>,
}

impl Rescan {
    pub fn new(command: CommandId, until: i64, had: BTreeSet<(u32, u32)>, search: &[Part]) -> Self {
        let mut rescan = Self { command, until, had, ..Self::default() };
        for part in search {
            match part {
                Part::Whole => rescan.whole = true,
                Part::Seasons(seasons) => rescan.seasons.extend(seasons),
                Part::Episodes(episodes) => rescan.episodes.extend(episodes),
                // Nothing still to air is looked for.
                Part::Coming => {}
            }
        }
        rescan
    }

    /// This one, for what waited for `earlier` too.
    pub fn with(mut self, earlier: Self) -> Self {
        self.had.extend(earlier.had);
        self.whole |= earlier.whole;
        self.seasons.extend(earlier.seasons);
        self.episodes.extend(earlier.episodes);
        self
    }

    /// Leaves out what `still`, all that's asked of the title now, doesn't
    /// ask for.
    fn narrow(&mut self, still: &Asked) {
        let asks = |season: u32| still.asks_season(season) || (still.coming && season > 0);
        self.whole &= still.all;
        self.seasons.retain(|s| still.asks_season(*s));
        self.had.retain(|(s, _)| asks(*s));
        self.episodes.retain(|(s, _)| asks(*s));
    }

    /// Whether the search that waits is for `episode` too; `None` for a
    /// movie.
    pub fn looks_for(&self, episode: Option<(u32, u32)>) -> bool {
        episode.map_or(self.whole, |(season, number)| {
            (self.whole && season > 0) || self.seasons.contains(&season) || self.episodes.contains(&(season, number))
        })
    }

    /// What's to be looked for, each season by itself.
    fn search(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        if self.whole {
            parts.push(Part::Whole);
        }
        parts.extend(self.seasons.iter().map(|season| Part::Seasons(vec![*season])));
        if !self.episodes.is_empty() {
            parts.push(Part::Episodes(self.episodes.iter().copied().collect()));
        }
        parts
    }

    /// Leaves out `part`, which has been looked for: what the service has of
    /// it from now on is news.
    fn sent(&mut self, part: &Part) {
        match part {
            Part::Whole => {
                self.whole = false;
                self.had.retain(|(season, _)| *season == 0);
            }
            Part::Seasons(seasons) => {
                self.seasons.retain(|s| !seasons.contains(s));
                self.had.retain(|(s, _)| !seasons.contains(s));
            }
            Part::Episodes(episodes) => {
                self.episodes.clear();
                self.had.retain(|e| !episodes.contains(e));
            }
            Part::Coming => {}
        }
    }
}

/// How a search that waited for a rescan went.
#[derive(PartialEq, Eq)]
enum Looked {
    /// It's done with, sent or not.
    Done,
    /// It waits for another rescan, asked for since.
    Again,
    /// The service can't take it now.
    Later,
}

/// Whether the service may say it has a file of any of `wanted`, episodes
/// of `title` that aren't here: what its [`Fulfiller::episodes`] would tell.
pub fn may_have(title: &Title, wanted: &[(u32, u32)]) -> bool {
    title.seasons.iter().any(|s| s.files > 0 && wanted.iter().any(|(season, _)| *season == s.number))
}

/// What of `title` the service says it has, though none of it is here:
/// those of `wanted` among its `listed` episodes, or, with none to name, a
/// movie. `None` when it says it has nothing of it.
pub fn had(title: &Title, wanted: &[(u32, u32)], listed: &[EpisodeState]) -> Option<BTreeSet<(u32, u32)>> {
    if title.kind == Kind::Movies {
        return title.has_file.then(BTreeSet::new);
    }
    let had: BTreeSet<_> =
        listed.iter().filter(|e| e.has_file).map(|e| (e.season, e.number)).filter(|e| wanted.contains(e)).collect();
    (!had.is_empty()).then_some(had)
}

impl Automation {
    /// Has `title` rescanned, and keeps `search` until it has been. False
    /// when the service won't: it's looked for at once.
    pub(crate) async fn rescan(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: TitleId,
        had: BTreeSet<(u32, u32)>,
        search: &[Part],
    ) -> Result<bool, AutomationError> {
        let command = match fulfiller.rescan(title).await {
            Ok(command) => command,
            Err(err) => {
                tracing::info!(%connection, "a title can't be rescanned before it's looked for: {err}");
                return Ok(false);
            }
        };
        let until = self.inner.context.now_ms().saturating_add(context::ms(RESCAN_AT_MOST));
        let rescan = Rescan::new(command, until, had, search);
        crate::titles::change_pending(&self.inner.db, connection, title, |pending| {
            pending.rescan = Some(match pending.rescan.take() {
                Some(earlier) => rescan.with(earlier),
                None => rescan,
            });
        })
        .await?;
        Ok(true)
    }

    /// Looks for what waited for a rescan that's done, and paces the next
    /// look at those that aren't. Whether anything was looked for.
    pub(crate) async fn finish_rescans(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
    ) -> Result<bool, AutomationError> {
        let (mut waiting, mut searched, mut down, mut later) = (false, false, false, false);
        for (title, pending) in crate::titles::pending(&self.inner.db, connection).await? {
            let Some(rescan) = pending.rescan else { continue };
            let in_time = self.inner.context.now_ms() < rescan.until;
            let running = in_time
                && (down
                    || match tokio::time::timeout(LOOK_AT_MOST, fulfiller.running(rescan.command)).await {
                        Ok(Ok(running)) => running,
                        Ok(Err(err)) => {
                            down = err.may_pass();
                            down
                        }
                        Err(_) => {
                            down = true;
                            true
                        }
                    });
            let looked = match running {
                true => Looked::Again,
                false => self.search_rescanned(connection, fulfiller, title, rescan.command).await?,
            };
            later |= looked == Looked::Later;
            searched |= looked == Looked::Done;
            // Past its time, at the next read.
            waiting |= in_time && looked != Looked::Done;
        }
        // Less often while the service fails.
        let every = self.inner.timings.rescan * if down || later { 10 } else { 1 };
        let next = waiting.then(|| self.elapsed() + every);
        self.pacer().look_at_rescans(connection, next);
        Ok(searched)
    }

    /// Has `title`, whose rescan `command` is done, monitored where the
    /// service stopped as it found a file gone, and looked for. When the
    /// service never takes it, what it was for has failed, and can be asked
    /// for again.
    async fn search_rescanned(
        &self,
        connection: Uuid,
        fulfiller: &dyn Fulfiller,
        title: TitleId,
        command: CommandId,
    ) -> Result<Looked, AutomationError> {
        let db = &self.inner.db;
        let _sending = self.hold(connection).await;
        // Read again once held: it may be asked for anew, or by nobody.
        let Some(mut rescan) = crate::titles::get(db, connection, title).await?.and_then(|t| t.pending.rescan) else {
            return Ok(Looked::Done);
        };
        if rescan.command != command {
            return Ok(Looked::Again);
        }
        let requests = self.inner.catalog.requests_of_title(connection, title, Uuid::nil()).await?;
        rescan.narrow(&requests.iter().fold(Asked::default(), |still, r| still.with(&r.asked)));
        if let Err(err) = look_for(fulfiller, title, &mut rescan).await {
            if err.may_pass() && self.inner.context.now_ms() < rescan.until + SEARCH_AT_MOST_MS {
                tracing::info!(%connection, "a title that was rescanned can't be looked for yet: {err}");
                // Without what has been.
                crate::titles::change_pending(db, connection, title, |pending| pending.rescan = Some(rescan)).await?;
                return Ok(Looked::Later);
            }
            tracing::warn!(%connection, "a title that was rescanned can't be looked for: {err}");
            let works: HashSet<Uuid> = requests.iter().map(|r| r.work).collect();
            let mut wants = self.inner.catalog.wants_on(connection).await?;
            wants.retain(|w| {
                works.contains(&w.root)
                    && matches!(w.state.as_str(), "wanted" | "searching")
                    && rescan.looks_for(w.episode)
            });
            // One still to air comes by itself, as it's monitored; not one
            // the service had a file of.
            let listed = self.inner.catalog.wants_of(&wants.iter().map(|w| w.id).collect::<Vec<_>>()).await?;
            wants.retain(|w| {
                w.episode.is_none_or(|e| rescan.had.contains(&e)) || listed.get(&w.id).is_some_and(|l| !l.to_air)
            });
            self.fail_wants(connection, wants.iter().map(|w| (w.id, w.since)), Some(NOT_SEARCHED)).await?;
        }
        crate::titles::change_pending(db, connection, title, |pending| pending.rescan = None).await?;
        Ok(Looked::Done)
    }
}

/// Has what `rescan` waited for monitored and looked for, and leaves in it
/// what's still to be.
async fn look_for(fulfiller: &dyn Fulfiller, title: TitleId, rescan: &mut Rescan) -> Result<(), FulfillerError> {
    if fulfiller.kind() == Kind::Movies && rescan.whole {
        fulfiller.monitor(title, &Part::Whole, true).await?;
    } else if !rescan.had.is_empty() {
        // Those it still lists: it may have read the show again.
        let listed = fulfiller.episodes(title).await?;
        let had = listed.iter().map(|e| (e.season, e.number)).filter(|e| rescan.had.contains(e)).collect::<Vec<_>>();
        if !had.is_empty() {
            fulfiller.monitor(title, &Part::Episodes(had), true).await?;
        }
    }
    for part in rescan.search() {
        fulfiller.search(title, &part).await?;
        rescan.sent(&part);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_no_longer_asked_for_isnt_looked_for() {
        let search = [Part::Whole, Part::Seasons(vec![0, 2]), Part::Episodes(vec![(1, 1), (0, 3)])];
        let all = Rescan::new(7, 0, BTreeSet::from([(1, 1), (0, 3)]), &search);
        let narrowed = |still: &Asked| {
            let mut rescan = all.clone();
            rescan.narrow(still);
            (rescan.search(), rescan.had.len())
        };
        assert_eq!(
            narrowed(&Asked::all()),
            (vec![Part::Whole, Part::Seasons(vec![2]), Part::Episodes(vec![(1, 1)])], 1),
            "not its specials"
        );
        let second = Asked { seasons: [2].into(), ..Asked::default() };
        assert_eq!(narrowed(&second), (vec![Part::Seasons(vec![2])], 0));
        assert_eq!(narrowed(&Asked::coming()), (vec![Part::Episodes(vec![(1, 1)])], 1), "one that has aired since");
        assert_eq!(narrowed(&Asked::default()), (vec![], 0));
    }
}
