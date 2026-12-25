//! Plex's matches (moving-in.md#matches): each movie and show found here
//! by its files takes the match Plex gives it, as finding finds them. A
//! work still waiting for its match takes Plex's ids, for matching to
//! fetch it by; one matched to something else is matched again. What
//! someone chose here stays. Each is kept as brought, so moving in again
//! tells a match it brought from one changed here since.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use catalog::{MatchNow, MatchPut};
use jobs::{Class, JobCx, JobError};
use metadata::fix::{FixError, Fixed};
use metadata_api::ProviderError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::MovingIn;
use crate::run::{MATCH, failed};
use crate::store::{BroughtThing, Matchable, Run, Store};
use crate::types::{MatchCounts, MatchesNotKept};

/// A match brought, by the title's key on Plex, with the work it went on.
const BROUGHT: &str = "match";
/// One that couldn't be, and why: not tried again by the same move.
const TRIED: &str = "match_tried";
/// Titles listed for each reason a match wasn't kept, at most.
const LISTED: usize = 20;

/// TMDB doesn't know what Plex matched it to.
const UNKNOWN: &str = "unknown";
/// Kept apart here from the title that has the match.
const APART: &str = "apart";
/// Several of Plex's shows are one here.
const TOGETHER: &str = "together";
/// TMDB couldn't be asked.
const NOT_ASKED: &str = "not_asked";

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

/// What became of one tried.
enum Did {
    /// It's on this work.
    Brought(Uuid),
    /// It can't be kept, which is recorded.
    NotKept,
    /// The work changed meanwhile: looked at again.
    Stale,
    /// TMDB can't be asked now.
    Away,
}

/// Whether two lists of ids name the same title: one they share does.
fn share(a: &Ids, b: &Ids) -> bool {
    a.iter().any(|id| b.contains(id))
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
}

impl Look {
    fn verdict(&self, title: &Title) -> Option<Verdict> {
        if title.ids.is_empty() {
            return None;
        }
        let now = self.now.get(&title.work)?;
        if share(&now.ids, &title.ids) {
            return Some(Verdict::Same);
        }
        let brought = self.brought.get(&title.key);
        // The owner's mark is an earlier look's or move's own where the
        // work is still matched as it left it.
        let ours = self.on_work.get(&title.work).into_iter().flatten().any(|key| {
            let record = self.brought.get(key).map(|(_, record)| record);
            record.is_some_and(|r| (*key == title.key || r.run == self.run) && share(&now.ids, &r.ids))
        });
        let chosen = now.origin == "owners_own"
            || if title.show {
                now.by_owner
            } else {
                now.copies.iter().any(|(copy, by_owner)| *by_owner && title.copies.contains(copy))
            };
        if chosen && !ours {
            return Some(Verdict::KeptHere);
        }
        if let Some(tried) = self.tried.get(&title.key).filter(|tried| tried.run == self.run) {
            return Some(Verdict::NotKept(tried.why.clone()));
        }
        // Brought already, and it isn't there any more: TMDB didn't know
        // the ids, and it was matched by its name.
        if let Some((target, record)) = brought.filter(|(_, record)| share(&record.ids, &title.ids)) {
            let on_it = *target == Some(title.work);
            let nowhere = record.run == self.run
                && target.is_none_or(|target| !self.now.contains_key(&target))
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
            let someones = |(copy, by_owner): &(Uuid, bool)| *by_owner && !title.copies.contains(copy);
            if others().next().is_some() || (!ours && now.copies.iter().any(someones)) {
                return Some(Verdict::Put(Some(title.copies.clone())));
            }
        }
        Some(if now.origin == "unidentified" { Verdict::Put(None) } else { Verdict::Again })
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
    /// on a work that's to be matched to something else first, or the two
    /// would become one. Where each waits for another, the first goes.
    /// `away`: TMDB can't be asked, so none that needs it.
    fn next(&self, verdicts: &[Option<Verdict>], away: bool) -> Vec<usize> {
        let to_bring = |at: &usize| matches!(verdicts.get(*at), Some(Some(Verdict::Put(_) | Verdict::Again)));
        let all: Vec<usize> = (0..self.titles.len()).filter(to_bring).collect();
        let changing: HashSet<Uuid> = all.iter().map(|at| self.titles[*at].work).collect();
        let mut held: HashMap<(bool, &(String, String)), Uuid> = HashMap::new();
        for title in &self.titles {
            if let Some(now) = self.now.get(&title.work).filter(|_| changing.contains(&title.work)) {
                held.extend(now.ids.iter().map(|id| ((title.show, id), title.work)));
            }
        }
        let free: Vec<usize> = all
            .iter()
            .copied()
            .filter(|at| {
                let title = &self.titles[*at];
                let holder = |id| held.get(&(title.show, id)).is_some_and(|holder| *holder != title.work);
                !title.ids.iter().any(holder)
            })
            .collect();
        let next = if free.is_empty() && !away { all.into_iter().take(1).collect() } else { free };
        next.into_iter().filter(|at| !away || verdicts[*at] != Some(Verdict::Again)).collect()
    }
}

impl MovingIn {
    /// Brings the matches of the titles found so far, and counts them.
    pub(crate) async fn matches(
        &self,
        run: &mut Run,
        job: &JobCx,
        locations: &[(Uuid, PathBuf)],
    ) -> Result<Matching, JobError> {
        let (mut away, mut put, mut fetched) = (false, false, false);
        let ended = loop {
            self.write(run, self.inner.store.follow_copies(run.id)).await?.map_err(failed)?;
            let look = self.look_at_matches(run, locations).await?;
            let verdicts: Vec<Option<Verdict>> = look.titles.iter().map(|title| look.verdict(title)).collect();
            let next = look.next(&verdicts, away);
            let (mut touched, mut moved) = (HashSet::new(), false);
            for at in next {
                let (title, Some(verdict)) = (&look.titles[at], &verdicts[at]) else { continue };
                // One already changed in this look is looked at again; and
                // once TMDB is away, those that need it wait.
                if touched.contains(&title.work) || (away && *verdict == Verdict::Again) {
                    continue;
                }
                if job.should_stop() || self.stopped(run).await? {
                    return Ok(Matching::Stopped);
                }
                let Some(now) = look.now.get(&title.work) else { continue };
                let did = match verdict {
                    Verdict::Put(copies) => self.put(run, title, now, copies.as_deref()).await?,
                    _ => self.match_again(run, title, now).await?,
                };
                match did {
                    Did::Brought(work) => {
                        touched.extend([title.work, work]);
                        put |= *verdict != Verdict::Again;
                        fetched |= *verdict == Verdict::Again;
                        moved = true;
                    }
                    Did::NotKept => moved = true,
                    Did::Stale => {}
                    Did::Away => away = true,
                }
            }
            if moved {
                continue;
            }
            run.progress.care.matches = look.counts(&verdicts);
            let left = verdicts.iter().flatten().any(|v| matches!(v, Verdict::Put(_) | Verdict::Again));
            let waiting = look.titles.iter().zip(&verdicts).any(|(title, verdict)| {
                *verdict == Some(Verdict::Same)
                    && look.now.get(&title.work).is_some_and(|now| now.origin == "unidentified" && !now.tried)
            });
            break (left, waiting);
        };
        self.follow_matches(run, put || ended.1, fetched).await?;
        let asked = ended.1 && self.inner.jobs.get().is_some_and(|jobs| jobs.knows(MATCH)) && self.has_tmdb().await?;
        // Left with TMDB not away: there's no key to ask it with, or the
        // works keep changing, and it's looked at again.
        Ok(if asked || (ended.0 && self.has_tmdb().await?) { Matching::Waits } else { Matching::Done })
    }

    async fn has_tmdb(&self) -> Result<bool, JobError> {
        Ok(metadata::provider(&self.inner.connections).await.map_err(failed)?.is_some())
    }

    /// Queues what follows matches brought: matching the works that took
    /// ids, and fetching the pictures of those matched again.
    async fn follow_matches(&self, run: &Run, to_match: bool, fetched: bool) -> Result<(), JobError> {
        let Some(jobs) = self.inner.jobs.get() else { return Ok(()) };
        if to_match && jobs.knows(MATCH) && !self.settling(run).await? {
            for library in run.progress.libraries.iter().filter_map(|l| l.library) {
                metadata::queue(jobs, library, Class::New).await.map_err(failed)?;
            }
        }
        if fetched && jobs.knows(metadata::artwork::FETCH) {
            metadata::artwork::queue(jobs, Class::New).await.map_err(failed)?;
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
        let mut on_work: HashMap<Uuid, Vec<String>> = HashMap::new();
        for (key, (target, _)) in &brought {
            if let Some(target) = target {
                on_work.entry(*target).or_default().push(key.clone());
            }
        }
        Ok(Look { run: run.id, titles, now, brought, tried, on_work, by_work })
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

    /// Puts `title`'s ids on its work, or on `copies` of it alone, and
    /// records it, in one write.
    async fn put(&self, run: &Run, title: &Title, now: &MatchNow, copies: Option<&[Uuid]>) -> Result<Did, JobError> {
        let changed = now.origin == "provider";
        let put = async {
            let mut tx = self.inner.store.db().write().await.map_err(failed)?;
            let put = self.inner.catalog.put_match(&mut tx, title.work, now.revision, copies, &title.ids);
            let put = put.await.map_err(failed)?;
            if let MatchPut::On(work) = put {
                let record = json(&Record { ids: title.ids.clone(), run: run.id, changed });
                Store::set_brought_in(&mut tx, &run.server_id, BROUGHT, &title.key, Some(work), Some(&record))
                    .await
                    .map_err(failed)?;
                tx.commit().await.map_err(failed)?;
            }
            Ok(put)
        };
        match self.write(run, put).await?? {
            // Ids alone show nowhere until matching fetches by them.
            MatchPut::On(work) if work == title.work => Ok(Did::Brought(work)),
            MatchPut::On(work) => {
                let holding = self.inner.catalog.libraries_holding(&[title.work, work]).await.map_err(failed)?;
                self.tell_matched(&[title.work, work], &holding.libraries);
                Ok(Did::Brought(work))
            }
            MatchPut::KeptApart => self.not_kept(run, title, APART).await,
            MatchPut::Stale => Ok(Did::Stale),
        }
    }

    /// Matches `title`'s work again, to what Plex has it matched to: by the
    /// first of its ids TMDB knows.
    async fn match_again(&self, run: &Run, title: &Title, now: &MatchNow) -> Result<Did, JobError> {
        let (catalog, connections) = (&self.inner.catalog, &self.inner.connections);
        let libraries = catalog.libraries_holding(&[title.work]).await.map_err(failed)?.libraries;
        for provider in ["tmdb", "tvdb", "imdb"] {
            let Some((_, id)) = title.ids.iter().find(|(p, _)| p == provider) else { continue };
            // Asked for outside [`Self::write`], for a stop not to wait for
            // the answer.
            let fetched = metadata::fix::fetch(catalog, connections, title.work, None, provider, id).await;
            let fixed = match fetched {
                // Changed by someone since it was looked at: looked at again.
                Ok(Ok(fetched)) if fetched.revision != now.revision => Ok(Fixed::Stale),
                Ok(Ok(fetched)) => {
                    if self.stopped(run).await? {
                        return Ok(Did::Stale);
                    }
                    // Recorded with it, for a move picked up after to know
                    // the mark as its own.
                    let write = async {
                        let fixed = fetched.write(catalog, None).await.map_err(failed)?;
                        let work = match fixed {
                            Fixed::Matched => title.work,
                            Fixed::Merged { into } => into,
                            _ => return Ok(fixed),
                        };
                        let record = json(&Record { ids: title.ids.clone(), run: run.id, changed: true });
                        let store = &self.inner.store;
                        store
                            .set_brought(&run.server_id, BROUGHT, &title.key, Some(work), Some(&record))
                            .await
                            .map_err(failed)?;
                        Ok::<_, JobError>(fixed)
                    };
                    let fixed = self.write(run, write).await??;
                    Ok(fixed)
                }
                Ok(Err(fixed)) => Ok(fixed),
                Err(err) => Err(err),
            };
            let work = match fixed {
                Ok(Fixed::Matched) => title.work,
                Ok(Fixed::Merged { into }) => into,
                Ok(Fixed::NotFound) => continue,
                Ok(Fixed::KeptApart) => return self.not_kept(run, title, APART).await,
                Ok(Fixed::Stale) => return Ok(Did::Stale),
                Err(FixError::Provider(ProviderError::Malformed(why))) => {
                    tracing::warn!(work = %title.work, "Plex's match can't be read from the provider: {why}");
                    return self.not_kept(run, title, NOT_ASKED).await;
                }
                Err(err @ (FixError::Provider(_) | FixError::NoProvider)) => {
                    tracing::info!("the provider can't be asked for Plex's matches now: {err}");
                    return Ok(Did::Away);
                }
                Err(err) => return Err(failed(err)),
            };
            self.tell_matched(&[title.work, work], &libraries);
            return Ok(Did::Brought(work));
        }
        self.not_kept(run, title, UNKNOWN).await
    }

    /// Records that `title`'s match can't be kept, and why.
    async fn not_kept(&self, run: &Run, title: &Title, why: &str) -> Result<Did, JobError> {
        let tried = json(&Tried { run: run.id, why: why.to_owned() });
        let kept = self.inner.store.set_brought(&run.server_id, TRIED, &title.key, None, Some(&tried));
        self.write(run, kept).await?.map_err(failed)?;
        Ok(Did::NotKept)
    }

    /// Tells of `works` whose match changed: what shows them is read again,
    /// and what plays from `libraries` checked against their ratings.
    fn tell_matched(&self, works: &[Uuid], libraries: &[Uuid]) {
        for work in works {
            self.inner.works_written.send(*work);
        }
        for library in libraries {
            self.tell_ratings_written(*library);
        }
    }
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

/// What's kept of one, if it can be read.
fn read<T: serde::de::DeserializeOwned>(thing: &BroughtThing) -> Option<T> {
    serde_json::from_str(thing.value.as_deref()?).ok()
}
