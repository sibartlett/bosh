//! Plex's matches (moving-in.md#matches): each movie and show found here
//! by its files takes the match Plex gives it, as finding finds them. A
//! work still waiting for its match takes Plex's ids, for matching to
//! fetch it by; one matched to something else is matched again. What
//! someone chose here stays. Each is kept as brought, so moving in again
//! tells a match it brought from one changed here since.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use catalog::{MatchNow, MatchPut, Tx};
use futures_util::future::join_all;
use jobs::{Class, JobCx, JobError};
use metadata::fix::{Fetched, FixError, Fixed};
use metadata_api::ProviderError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::MovingIn;
use crate::run::{MATCH, failed};
use crate::store::{BroughtThing, Matchable, Run, Store, json};
use crate::types::{MatchCounts, MatchesNotKept};

/// A match brought, by the title's key on Plex, with the work it went on.
const BROUGHT: &str = "match";
/// One that couldn't be, or isn't to be, and why: not tried again by the
/// same move.
const TRIED: &str = "match_tried";
/// Titles asked for at once, as matching asks.
const AT_ONCE: usize = 8;
/// Titles listed for each reason a match wasn't kept, at most.
const LISTED: usize = 20;

/// Titles in one work here, at most, for their matches to be looked at:
/// more aren't films or shows, and each is compared with the others.
const IN_ONE: usize = 100;

/// TMDB doesn't know what Plex matched it to.
const UNKNOWN: &str = "unknown";
/// Kept apart here from the title that has the match.
const APART: &str = "apart";
/// Several of Plex's titles are one here.
const TOGETHER: &str = "together";
/// TMDB couldn't be asked.
const NOT_ASKED: &str = "not_asked";
/// Of a title in a work someone here had chosen the match of as the move
/// began: kept with those tried, by both ([`chosen_key`]), as another
/// title's match may join the work since.
const CHOSEN: &str = "chosen";

/// How a look at the matches ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Matching {
    /// Each is brought, or can't be.
    Done,
    /// TMDB is yet to be asked of some.
    Waits,
    /// The run stopped, or its job was asked to.
    Stopped,
}

type Ids = Vec<(String, String)>;

/// What's kept of a match brought.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// Plex's ids, as it was brought.
    ids: Ids,
    run: Uuid,
    /// The work was matched to something else.
    changed: bool,
    /// A movie's copies it was put on, marked as the owner's by it.
    #[serde(default)]
    copies: Vec<Uuid>,
}

/// What's kept of one that couldn't be brought.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Tried {
    run: Uuid,
    why: String,
}

/// A movie or show of Plex's in a work here.
#[derive(Debug, Clone)]
struct Title {
    key: String,
    show: bool,
    name: String,
    /// The ids Plex matched it by; none for one it didn't match.
    ids: Ids,
    work: Uuid,
    /// The copies its files are there, for a movie.
    copies: Vec<Uuid>,
}

/// What's to be done of a title's match.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    /// Nothing: the work is matched as Plex has it.
    Same,
    /// Nothing: someone here chose otherwise.
    KeptHere,
    /// It can't be kept.
    NotKept(String),
    /// Its ids go on the work, which waits for its match: on these copies
    /// alone, out of the work, where the rest aren't the title.
    Put(Option<Vec<Uuid>>),
    /// The work, matched to something else, is matched again.
    Again,
}

/// What bringing the matches of some titles, together, came to.
enum Did {
    /// They're on these works, one for each.
    Brought(Vec<Uuid>),
    /// One can't be kept, which is recorded.
    NotKept,
    /// A work changed meanwhile: looked at again.
    Stale,
}

/// How a title's match is brought.
enum Way {
    /// Its ids go on the work, or on these copies of it alone.
    Put(Option<Vec<Uuid>>),
    /// The work becomes what was fetched.
    Write(Box<Fetched>),
}

/// How the matches stand.
pub(crate) struct Matched {
    pub ended: Matching,
    /// Some were brought: titles may be found by their ids on other works
    /// now, or by their files since.
    pub changed: bool,
    /// The works still to be matched to something else.
    pub left: Vec<Uuid>,
}

impl Matched {
    fn stopped() -> Self {
        Self { ended: Matching::Stopped, changed: false, left: Vec::new() }
    }
}

/// What asking TMDB of a title came to.
enum Asked {
    /// What's needed is here.
    Ready(Way),
    /// It can't be kept, and why.
    NotKept(&'static str),
    /// It can't be asked now.
    Away,
    /// The work changed meanwhile: looked at again.
    Changed,
}

/// Whether two lists of ids name the same title: one they share does.
fn share(a: &Ids, b: &Ids) -> bool {
    a.iter().any(|id| b.contains(id))
}

/// What's kept as [`CHOSEN`] is by this key: another work `title` is in
/// may take its match still.
fn chosen_key(title: &Title) -> String {
    format!("{}/{}", title.key, title.work)
}

/// The titles, with what their works are matched to and what earlier
/// looks, and moves, kept.
struct Look {
    run: Uuid,
    titles: Vec<Title>,
    now: HashMap<Uuid, MatchNow>,
    brought: HashMap<String, (Option<Uuid>, Record)>,
    tried: HashMap<String, Tried>,
    /// What of `brought` is on each work, by its key.
    on_work: HashMap<Uuid, Vec<String>>,
    /// The titles in each work, by their places in `titles`.
    by_work: HashMap<Uuid, Vec<usize>>,
    /// The works titles were found in by their ids.
    by_ids: HashSet<Uuid>,
}

impl Look {
    fn verdict(&self, title: &Title) -> Option<Verdict> {
        if title.ids.is_empty() {
            return None;
        }
        let now = self.now.get(&title.work)?;
        // One looked for by some of the ids in vain takes the rest.
        let lacks = now.origin == "unidentified" && now.tried && title.ids.iter().any(|id| !now.ids.contains(id));
        if share(&now.ids, &title.ids) && !lacks {
            return Some(Verdict::Same);
        }
        if self.kept_chosen(title) || self.chosen(title, now) {
            return Some(Verdict::KeptHere);
        }
        if let Some(tried) = self.tried_of(title) {
            return Some(Verdict::NotKept(tried.why.clone()));
        }
        // Brought by this move, and it isn't there any more: TMDB didn't
        // know the ids, and it was matched by its name.
        let brought = self.brought.get(&title.key).filter(|(_, r)| r.run == self.run && share(&r.ids, &title.ids));
        if let Some((target, _)) = brought {
            let on_it = *target == Some(title.work);
            let nowhere = target.is_none_or(|target| !self.now.contains_key(&target))
                && !self.titles.iter().any(|other| {
                    other.key == title.key && self.now.get(&other.work).is_some_and(|now| share(&now.ids, &title.ids))
                });
            if on_it || nowhere {
                return Some(Verdict::NotKept(UNKNOWN.to_owned()));
            }
        }
        // A movie isn't looked up by TheTVDB's id.
        if !title.show && title.ids.iter().all(|(provider, _)| provider == "tvdb") {
            return Some(Verdict::NotKept(UNKNOWN.to_owned()));
        }
        let others = || {
            let here = self.by_work.get(&title.work).into_iter().flatten().filter_map(|at| self.titles.get(*at));
            here.filter(|other| other.key != title.key && !share(&other.ids, &title.ids))
        };
        if title.show {
            // A show's folders aren't split: its episodes stay together.
            if others().any(|other| !other.ids.is_empty()) {
                return Some(Verdict::NotKept(TOGETHER.to_owned()));
            }
        } else {
            // Of titles that have a file in common, one takes its match:
            // the one whose match the work has, or the first.
            let same_file = |other: &&Title| other.copies.iter().any(|copy| title.copies.contains(copy));
            let first = |other: &Title| {
                share(&now.ids, &other.ids) || (other.key < title.key && self.tried_of(other).is_none())
            };
            if others().filter(same_file).any(|other| !other.ids.is_empty() && first(other)) {
                return Some(Verdict::NotKept(TOGETHER.to_owned()));
            }
            let mut rest = now.copies.iter().filter(|(copy, _)| !title.copies.contains(copy)).peekable();
            let others_there = rest.peek().is_some() && others().any(|other| !same_file(&other));
            if others_there || rest.any(|(copy, by_owner)| *by_owner && !self.put_on(title, now, copy)) {
                return Some(Verdict::Put(Some(title.copies.clone())));
            }
        }
        Some(if now.origin == "unidentified" { Verdict::Put(None) } else { Verdict::Again })
    }

    /// What this run kept of `title`, when it couldn't be brought or isn't
    /// to be.
    fn tried_of(&self, title: &Title) -> Option<&Tried> {
        self.tried.get(&title.key).filter(|tried| tried.run == self.run)
    }

    /// Whether this run found that someone here had chosen the match of
    /// `title`'s work.
    fn kept_chosen(&self, title: &Title) -> bool {
        self.tried.get(&chosen_key(title)).is_some_and(|tried| tried.run == self.run)
    }

    /// What was brought to `title`'s work that it still has, by the keys of
    /// the titles it was brought for.
    fn stands(&self, title: &Title, now: &MatchNow) -> impl Iterator<Item = (&String, &Record)> {
        let on_work = self.on_work.get(&title.work).into_iter().flatten();
        let records = on_work.filter_map(|key| Some((key, &self.brought.get(key)?.1)));
        records.filter(|(_, record)| share(&now.ids, &record.ids))
    }

    /// Whether the owner's mark on `copy`, in `title`'s work, is a move's.
    fn put_on(&self, title: &Title, now: &MatchNow, copy: &Uuid) -> bool {
        self.stands(title, now).any(|(_, record)| record.copies.contains(copy))
    }

    /// Whether what `title`'s work is matched to was brought by a move, for
    /// this title or for another on the same work: an owner's mark on it is
    /// the move's own then. One brought for another by an earlier move is
    /// only on the copies it was put on, as someone here may have matched
    /// others to the same since; a show's is while that other is still here,
    /// when neither takes a match of its own.
    fn ours(&self, title: &Title, now: &MatchNow) -> bool {
        let own = self.brought.get(&title.key).is_some_and(|(_, record)| share(&now.ids, &record.ids));
        if own || self.stands(title, now).any(|(_, record)| record.run == self.run) {
            return true;
        }
        if title.show {
            let here = self.by_work.get(&title.work).into_iter().flatten();
            let mut here = here.filter_map(|at| self.titles.get(*at));
            return here.any(|other| self.stands(title, now).any(|(key, _)| *key == other.key));
        }
        let mut marked =
            now.copies.iter().filter(|(copy, by_owner)| *by_owner && title.copies.contains(copy)).peekable();
        marked.peek().is_some() && marked.all(|(copy, _)| self.put_on(title, now, copy))
    }

    /// Whether someone here chose what `title`'s work is matched to.
    fn chosen(&self, title: &Title, now: &MatchNow) -> bool {
        let by_owner = if title.show {
            now.by_owner
        } else {
            now.copies.iter().any(|(copy, by_owner)| *by_owner && title.copies.contains(copy))
        };
        (now.origin == "owners_own" || by_owner) && !self.ours(title, now)
    }

    /// The titles someone here chose the match of, not yet kept as
    /// [`CHOSEN`].
    fn newly_chosen(&self) -> Vec<&Title> {
        let chosen = |t: &&Title| self.now.get(&t.work).is_some_and(|now| self.chosen(t, now));
        self.titles.iter().filter(|t| !t.ids.is_empty() && !self.kept_chosen(t)).filter(chosen).collect()
    }

    /// The titles matched as on Plex by what this run brought for another
    /// title of the same work, with whether that changed its match: not
    /// one someone here had matched so.
    fn settled(&self, verdicts: &[Option<Verdict>]) -> Vec<(&Title, bool)> {
        let same = self.titles.iter().zip(verdicts).filter(|(_, v)| **v == Some(Verdict::Same)).map(|(t, _)| t);
        same.filter(|t| !self.kept_chosen(t))
            .filter(|t| self.brought.get(&t.key).is_none_or(|(_, record)| !share(&record.ids, &t.ids)))
            .filter_map(|t| {
                let mut there = self.on_work.get(&t.work)?.iter().filter_map(|key| self.brought.get(key));
                there.find(|(_, r)| r.run == self.run && share(&r.ids, &t.ids)).map(|(_, r)| (t, r.changed))
            })
            .collect()
    }

    /// What became of the matches, as far as they've got.
    fn counts(&self, verdicts: &[Option<Verdict>]) -> MatchCounts {
        // A title in several works here is told once: by the first that
        // isn't matched as on Plex.
        let mut by_title: BTreeMap<&str, (&Title, &Verdict)> = BTreeMap::new();
        for (title, verdict) in self.titles.iter().zip(verdicts) {
            let Some(verdict) = verdict else { continue };
            let told = by_title.entry(&title.key).or_insert((title, verdict));
            if *told.1 == Verdict::Same {
                *told = (title, verdict);
            }
        }
        let mut counts = MatchCounts::default();
        let mut not_kept: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (key, (title, verdict)) in by_title {
            match verdict {
                Verdict::Same => {
                    counts.matched += 1;
                    let changed = |(_, record): &(Option<Uuid>, Record)| record.changed && record.run == self.run;
                    counts.changed += u64::from(self.brought.get(key).is_some_and(changed));
                }
                Verdict::KeptHere => counts.kept_here += 1,
                Verdict::NotKept(why) => not_kept.entry(why).or_default().push(&title.name),
                Verdict::Put(_) | Verdict::Again => not_kept.entry(NOT_ASKED).or_default().push(&title.name),
            }
        }
        counts.not_kept = not_kept
            .into_iter()
            .map(|(why, mut titles)| {
                titles.sort_unstable();
                MatchesNotKept {
                    why: why.to_owned(),
                    count: titles.len() as u64,
                    titles: titles.into_iter().take(LISTED).map(str::to_owned).collect(),
                }
            })
            .collect();
        counts
    }

    /// Of those to bring, the ones that can be now: not one whose match is
    /// on a work that's to be matched to something else whole, or the two
    /// would become one: that work's first. Where each waits for another,
    /// all of one circle go together; while TMDB is `away`, only one that
    /// doesn't need it.
    fn next(&self, verdicts: &[Option<Verdict>], away: bool) -> Next {
        let verdict = |at: usize| verdicts.get(at).and_then(Option::as_ref);
        let to_bring = |at: &usize| matches!(verdict(*at), Some(Verdict::Put(_) | Verdict::Again));
        let all: Vec<usize> = (0..self.titles.len()).filter(to_bring).collect();
        let mut in_work: HashMap<Uuid, Vec<usize>> = HashMap::new();
        for at in &all {
            in_work.entry(self.titles[*at].work).or_default().push(*at);
        }
        // Those none of whose copies stays as it is.
        let changing = in_work.iter().filter(|(work, titles)| {
            let copies = self.now.get(work).map(|now| now.copies.as_slice()).unwrap_or_default();
            let goes = |copy: &Uuid| titles.iter().any(|at| self.titles[*at].copies.contains(copy));
            titles.iter().any(|at| !matches!(verdict(*at), Some(Verdict::Put(Some(_)))))
                || copies.iter().all(|(copy, _)| goes(copy))
        });
        let mut held: HashMap<(bool, &(String, String)), Uuid> = HashMap::new();
        for (work, titles) in changing {
            let show = titles.first().is_some_and(|at| self.titles[*at].show);
            let ids = self.now.get(work).map(|now| now.ids.as_slice()).unwrap_or_default();
            held.extend(ids.iter().map(|id| ((show, id), *work)));
        }
        let holders = |at: usize| {
            let title = &self.titles[at];
            let holders = title.ids.iter().filter_map(|id| held.get(&(title.show, id)).copied());
            holders.filter(|holder| *holder != title.work).collect::<Vec<_>>()
        };
        let needs_tmdb = |at: &usize| verdict(*at) == Some(&Verdict::Again);
        let free = all.iter().copied().filter(|at| holders(*at).is_empty() && !(away && needs_tmdb(at)));
        let free: Vec<usize> = free.collect();
        if !free.is_empty() {
            return Next { titles: free, together: false };
        }
        // All that one waits for, however far, and itself.
        let waits_for = |from: usize| {
            let mut all = vec![from];
            let mut seen = HashSet::from([from]);
            let mut at = 0;
            while let Some(title) = all.get(at) {
                let next = holders(*title).into_iter().filter_map(|work| in_work.get(&work)).flatten();
                all.extend(next.copied().filter(|other| seen.insert(*other)).collect::<Vec<_>>());
                at += 1;
            }
            all
        };
        let splits = |at: &usize| matches!(verdict(*at), Some(Verdict::Put(Some(_))));
        for from in all.into_iter().filter(|at| !holders(*at).is_empty()) {
            let mut circle = waits_for(from);
            // One that waits for what doesn't wait for it comes after.
            if (away && circle.iter().any(needs_tmdb)) || !circle.iter().all(|at| waits_for(*at).contains(&from)) {
                continue;
            }
            // Copies leaving a work others leave too join the work that has
            // their match, as it can't be emptied and matched at once.
            if let Some(split) = circle.iter().copied().find(splits) {
                return Next { titles: vec![split], together: false };
            }
            // Of titles matched alike in one work, one brings it for all.
            let mut works = HashSet::new();
            circle.retain(|at| works.insert(self.titles[*at].work));
            return Next { titles: circle, together: true };
        }
        Next::default()
    }
}

/// The titles whose matches can be brought next.
#[derive(Debug, Default)]
struct Next {
    /// By their places in [`Look::titles`].
    titles: Vec<usize>,
    /// Each one's match is on another's work: all are brought in one write,
    /// or none.
    together: bool,
}

impl MovingIn {
    /// Brings the matches of the titles found so far, and counts them.
    pub(crate) async fn matches(
        &self,
        run: &mut Run,
        job: &JobCx,
        locations: &[(Uuid, PathBuf)],
    ) -> Result<Matched, JobError> {
        let (mut away, mut fetched, mut changed) = (false, false, false);
        // The works still to change, and whether some wait to be fetched.
        let (left, waiting) = loop {
            self.write(run, self.inner.store.follow_copies(run.id)).await?.map_err(failed)?;
            let look = self.look_at_matches(run, locations).await?;
            if self.keep_chosen(run, &look.newly_chosen()).await? {
                continue;
            }
            let verdicts: Vec<Option<Verdict>> = look.titles.iter().map(|title| look.verdict(title)).collect();
            let next = look.next(&verdicts, away);
            let was_away = away;
            // Works changed in this look, whose other titles are looked at
            // again, as are the titles brought in their other works.
            let (mut touched, mut keys, mut moved) = (HashSet::new(), HashSet::new(), false);
            let at_once = if next.together { next.titles.len().max(1) } else { AT_ONCE };
            for batch in next.titles.chunks(at_once) {
                if job.should_stop() {
                    return Ok(Matched::stopped());
                }
                let mut asked = Vec::new();
                for some in batch.chunks(AT_ONCE) {
                    let some = some.iter().filter_map(|at| Some((&look.titles[*at], verdicts[*at].as_ref()?)));
                    let some = some.filter_map(|(title, verdict)| Some((title, verdict, look.now.get(&title.work)?)));
                    asked.extend(
                        join_all(some.map(|(title, verdict, now)| async move {
                            (title, now, self.ask(title, verdict, now, away).await)
                        }))
                        .await,
                    );
                }
                let mut ready = Vec::new();
                let whole = asked.len();
                for (title, now, asked) in asked {
                    match asked? {
                        Asked::Ready(way) => ready.push((title, now, way)),
                        Asked::NotKept(why) => {
                            self.not_kept(run, title, why).await?;
                            moved = true;
                        }
                        Asked::Away => away = true,
                        Asked::Changed => {}
                    }
                }
                let sets = if next.together {
                    // One that can't be brought leaves the rest to another
                    // look.
                    if ready.len() == whole { vec![ready] } else { Vec::new() }
                } else {
                    ready.into_iter().map(|one| vec![one]).collect()
                };
                for set in sets {
                    if set.iter().any(|(title, ..)| touched.contains(&title.work) || keys.contains(&title.key)) {
                        continue;
                    }
                    if self.stopped(run).await? {
                        return Ok(Matched::stopped());
                    }
                    let works: Vec<Uuid> = set.iter().map(|(title, ..)| title.work).collect();
                    let brings: Vec<&String> = set.iter().map(|(title, ..)| &title.key).collect();
                    let writes = set.iter().any(|(.., way)| matches!(way, Way::Write(_)));
                    match self.bring_matches(run, &look, set).await? {
                        Did::Brought(on) => {
                            touched.extend(works.into_iter().chain(on));
                            keys.extend(brings);
                            fetched |= writes;
                            (moved, changed) = (true, true);
                        }
                        Did::NotKept => moved = true,
                        Did::Stale => {}
                    }
                }
            }
            // Once TMDB is away, what doesn't need it may go still.
            if moved || (away && !was_away) || self.record_settled(run, &look.settled(&verdicts)).await? {
                continue;
            }
            run.progress.care.matches = look.counts(&verdicts);
            let titles = || look.titles.iter().zip(&verdicts);
            let to_bring = titles().filter(|(_, v)| matches!(v, Some(Verdict::Put(_) | Verdict::Again)));
            let left: Vec<Uuid> = to_bring.map(|(title, _)| title.work).collect();
            let waiting = titles().any(|(title, verdict)| {
                *verdict == Some(Verdict::Same)
                    && look.now.get(&title.work).is_some_and(|now| now.origin == "unidentified" && !now.tried)
            });
            break (left, waiting);
        };
        self.follow_matches(run, waiting, fetched).await?;
        let to_fetch = waiting && self.inner.jobs.get().is_some_and(|jobs| jobs.knows(MATCH));
        // Left with TMDB not away: there's no key to ask it with, or the
        // works keep changing, and it's looked at again.
        let waits = (!left.is_empty() || to_fetch) && self.has_tmdb().await?;
        Ok(Matched { ended: if waits { Matching::Waits } else { Matching::Done }, changed, left })
    }

    /// Keeps that someone here chose the matches of `titles`, for the rest
    /// of the run. Whether there were any.
    async fn keep_chosen(&self, run: &Run, titles: &[&Title]) -> Result<bool, JobError> {
        if titles.is_empty() {
            return Ok(false);
        }
        let kept = json(&Tried { run: run.id, why: CHOSEN.to_owned() });
        let write = async {
            let mut tx = self.inner.store.db().write().await.map_err(failed)?;
            for title in titles {
                Store::set_brought_in(&mut tx, &run.server_id, TRIED, &chosen_key(title), None, Some(&kept))
                    .await
                    .map_err(failed)?;
            }
            tx.commit().await.map_err(failed)
        };
        self.write(run, write).await??;
        Ok(true)
    }

    /// Records the matches of `titles`, settled by another's
    /// ([`Look::settled`]), as brought too. Whether there were any.
    async fn record_settled(&self, run: &Run, titles: &[(&Title, bool)]) -> Result<bool, JobError> {
        if titles.is_empty() {
            return Ok(false);
        }
        let write = async {
            let mut tx = self.inner.store.db().write().await.map_err(failed)?;
            for (title, changed) in titles {
                self.record(&mut tx, run, title, title.work, *changed, &title.copies).await?;
            }
            tx.commit().await.map_err(failed)
        };
        self.write(run, write).await??;
        Ok(true)
    }

    async fn has_tmdb(&self) -> Result<bool, JobError> {
        Ok(metadata::provider(&self.inner.connections).await.map_err(failed)?.is_some())
    }

    /// Queues what follows matches brought: matching the works that took
    /// ids, and fetching the pictures of those matched again.
    async fn follow_matches(&self, run: &Run, to_match: bool, fetched: bool) -> Result<(), JobError> {
        let Some(jobs) = self.inner.jobs.get() else { return Ok(()) };
        if to_match && jobs.knows(MATCH) && self.has_tmdb().await? && !self.settling(run).await? {
            for library in run.progress.libraries.iter().filter_map(|l| l.library) {
                metadata::queue(jobs, library, Class::New).await.map_err(failed)?;
            }
        }
        if fetched && jobs.knows(metadata::artwork::FETCH) {
            metadata::queue_pictures(jobs).await;
        }
        Ok(())
    }

    async fn look_at_matches(&self, run: &Run, locations: &[(Uuid, PathBuf)]) -> Result<Look, JobError> {
        let store = &self.inner.store;
        let mut titles = Vec::new();
        for found in store.matchable(run.id).await.map_err(failed)? {
            titles.extend(self.in_works(found, locations).await?);
        }
        let brought: HashMap<String, (Option<Uuid>, Record)> = store
            .all_brought(&run.server_id, BROUGHT)
            .await
            .map_err(failed)?
            .into_iter()
            .filter_map(|(key, thing)| Some((key, (thing.target, read(&thing)?))))
            .collect();
        let tried = store
            .all_brought(&run.server_id, TRIED)
            .await
            .map_err(failed)?
            .into_iter()
            .filter_map(|(key, thing)| Some((key, read(&thing)?)))
            .collect();
        let mut works: Vec<Uuid> =
            titles.iter().map(|t| t.work).chain(brought.values().filter_map(|(target, _)| *target)).collect();
        works.sort_unstable();
        works.dedup();
        let now = self.inner.catalog.matches_now(&works).await.map_err(failed)?;
        let mut by_work: HashMap<Uuid, Vec<usize>> = HashMap::new();
        for (at, title) in titles.iter().enumerate() {
            by_work.entry(title.work).or_default().push(at);
        }
        for (work, here) in by_work.iter().filter(|(_, here)| here.len() > IN_ONE) {
            tracing::warn!(%work, titles = here.len(), "too many of Plex's titles are one here to take their matches");
            for at in here {
                titles[*at].ids.clear();
            }
        }
        let mut on_work: HashMap<Uuid, Vec<String>> = HashMap::new();
        for (key, (target, _)) in &brought {
            if let Some(target) = target {
                on_work.entry(*target).or_default().push(key.clone());
            }
        }
        let by_ids = store.works_by_ids(run.id).await.map_err(failed)?;
        Ok(Look { run: run.id, titles, now, brought, tried, on_work, by_work, by_ids })
    }

    /// The works `found`'s files are in: a movie of several files may be
    /// more than one here.
    async fn in_works(&self, found: Matchable, locations: &[(Uuid, PathBuf)]) -> Result<Vec<Title>, JobError> {
        let ids = found.ids.iter().filter_map(|id| id.split_once(':'));
        let ids = ids.map(|(provider, value)| (provider.to_owned(), value.to_owned())).collect();
        let title = Title {
            key: found.key,
            show: found.show,
            name: match found.year {
                Some(year) => format!("{} ({year})", found.title),
                None => found.title,
            },
            ids,
            work: found.work,
            copies: found.copy.into_iter().collect(),
        };
        let mut titles = vec![title];
        if found.files.len() < 2 {
            return Ok(titles);
        }
        for (file, size) in &found.files {
            let Some(here) = self.find_file(file, *size, locations).await? else { continue };
            let Some(copy) = here.copy else { continue };
            match titles.iter_mut().find(|t| t.work == here.work) {
                Some(title) if title.copies.contains(&copy) => {}
                Some(title) => title.copies.push(copy),
                None => {
                    let title = Title { work: here.work, copies: vec![copy], ..titles[0].clone() };
                    titles.push(title);
                }
            }
        }
        Ok(titles)
    }

    /// Asks for what's needed to do as `verdict` says of `title`: what Plex
    /// has it matched to, by the first of its ids TMDB knows, unless it's
    /// `away`. Asked outside [`Self::write`], for a stop not to wait for the
    /// answer.
    async fn ask(&self, title: &Title, verdict: &Verdict, now: &MatchNow, away: bool) -> Result<Asked, JobError> {
        if let Verdict::Put(copies) = verdict {
            return Ok(Asked::Ready(Way::Put(copies.clone())));
        }
        if away {
            return Ok(Asked::Away);
        }
        let (catalog, connections) = (&self.inner.catalog, &self.inner.connections);
        for provider in ["tmdb", "tvdb", "imdb"] {
            let Some((_, id)) = title.ids.iter().find(|(p, _)| p == provider) else { continue };
            return Ok(match metadata::fix::fetch(catalog, connections, title.work, None, provider, id).await {
                Ok(Ok(found)) if found.revision == now.revision => Asked::Ready(Way::Write(Box::new(found))),
                Ok(Err(Fixed::NotFound)) => continue,
                Ok(_) => Asked::Changed,
                Err(FixError::Provider(ProviderError::Malformed(why))) => {
                    tracing::warn!(work = %title.work, "Plex's match can't be read from the provider: {why}");
                    Asked::NotKept(NOT_ASKED)
                }
                Err(err @ (FixError::Provider(_) | FixError::NoProvider)) => {
                    tracing::info!("the provider can't be asked for Plex's matches now: {err}");
                    Asked::Away
                }
                Err(err) => return Err(failed(err)),
            });
        }
        Ok(Asked::NotKept(UNKNOWN))
    }

    /// Brings the matches of `set`, each of a work of its own, and records
    /// them, in one write: all of them or none. Several have each other's
    /// matches, so their works give up their ids first. Titles found in
    /// those works by their ids are to be looked for again.
    async fn bring_matches(&self, run: &Run, look: &Look, set: Vec<(&Title, &MatchNow, Way)>) -> Result<Did, JobError> {
        let catalog = &self.inner.catalog;
        let works: Vec<Uuid> = set.iter().map(|(title, ..)| title.work).collect();
        // Read first: a work merged into another is in none after.
        let writes = set.iter().any(|(.., way)| matches!(way, Way::Write(_)));
        let mut libraries = match writes {
            true => catalog.libraries_holding(&works).await.map_err(failed)?.libraries,
            false => Vec::new(),
        };
        let write = async {
            let mut tx = self.inner.store.db().write().await.map_err(failed)?;
            if works.iter().any(|work| look.by_ids.contains(work)) {
                Store::look_again_by_ids_in(&mut tx, run.id, &works).await.map_err(failed)?;
            }
            if set.len() > 1 {
                catalog.free_ids(&mut tx, &works).await.map_err(failed)?;
            }
            let mut on = Vec::new();
            for (title, now, way) in &set {
                let put = match way {
                    Way::Put(copies) => {
                        let copies = copies.as_deref();
                        catalog
                            .put_match(&mut tx, title.work, now.revision, copies, &title.ids)
                            .await
                            .map_err(failed)?
                    }
                    Way::Write(found) => {
                        let fixed;
                        (tx, fixed) = found.write_in(catalog, tx).await.map_err(failed)?;
                        match fixed {
                            Fixed::Matched => MatchPut::On(title.work),
                            Fixed::Merged { into } => MatchPut::On(into),
                            Fixed::KeptApart => MatchPut::KeptApart,
                            _ => MatchPut::Stale,
                        }
                    }
                };
                // The rest of what's written goes with `tx`.
                let work = match put {
                    MatchPut::On(work) => work,
                    MatchPut::KeptApart => return Ok(Err(Some(*title))),
                    MatchPut::Stale => return Ok(Err(None)),
                };
                // One in several works here changed if any did.
                let before = look.brought.get(&title.key).map(|(_, record)| record).filter(|r| r.run == run.id);
                let mut copies = match way {
                    Way::Put(Some(copies)) => copies.clone(),
                    _ => now.copies.iter().map(|(copy, _)| *copy).collect(),
                };
                copies.extend(before.iter().flat_map(|r| &r.copies));
                let changed = now.origin == "provider" || before.is_some_and(|r| r.changed);
                self.record(&mut tx, run, title, work, changed, &copies).await?;
                on.push(work);
            }
            tx.commit().await.map_err(failed)?;
            Ok::<_, JobError>(Ok(on))
        };
        let on = match self.write(run, write).await?? {
            Ok(on) => on,
            Err(Some(apart)) => {
                self.not_kept(run, apart, APART).await?;
                return Ok(Did::NotKept);
            }
            Err(None) => return Ok(Did::Stale),
        };
        catalog.told_my_list_moves().await;
        // Ids alone show nowhere until matching fetches by them.
        if writes || on != works {
            let mut told = [works, on.clone()].concat();
            told.sort_unstable();
            told.dedup();
            // Merged, those of the one it joined too.
            libraries.extend(catalog.libraries_holding(&told).await.map_err(failed)?.libraries);
            libraries.sort_unstable();
            libraries.dedup();
            for work in told {
                self.inner.works_written.send(work);
            }
            for library in libraries {
                self.tell_ratings_written(library);
            }
        }
        Ok(Did::Brought(on))
    }

    /// Records in `tx` that `title`'s match was brought, to `work`, on
    /// these `copies` of a movie.
    async fn record(
        &self,
        tx: &mut Tx,
        run: &Run,
        title: &Title,
        work: Uuid,
        changed: bool,
        copies: &[Uuid],
    ) -> Result<(), JobError> {
        let record = json(&Record { ids: title.ids.clone(), run: run.id, changed, copies: copies.to_vec() });
        Store::set_brought_in(tx, &run.server_id, BROUGHT, &title.key, Some(work), Some(&record)).await.map_err(failed)
    }

    /// Records that `title`'s match can't be kept, and why.
    async fn not_kept(&self, run: &Run, title: &Title, why: &str) -> Result<(), JobError> {
        let tried = json(&Tried { run: run.id, why: why.to_owned() });
        let kept = self.inner.store.set_brought(&run.server_id, TRIED, &title.key, None, Some(&tried));
        self.write(run, kept).await?.map_err(failed)
    }
}

/// What's kept of one, if it can be read.
fn read<T: serde::de::DeserializeOwned>(thing: &BroughtThing) -> Option<T> {
    serde_json::from_str(thing.value.as_deref()?).ok()
}
