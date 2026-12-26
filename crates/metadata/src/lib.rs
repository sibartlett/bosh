//! Metadata ([scanning.md](../../../specs/scanning.md#identifying)): telling
//! which work a copy is, by the provider's ids or by searching, and
//! fetching what the provider knows of it (steps 6 and 7 of
//! scanning.md#a-files-way-in).
//!
//! So far, movies and shows on TMDB ([`shows`] for shows). The [`MATCH`]
//! job finds a movie library's works
//! that a scan added as not yet identified and matches each: by an id its
//! names gave (TMDB's, or IMDb's looked up), else by searching for its
//! title and year ([`score`]). A work matched takes the provider's ids and
//! metadata, or merges into the work that has them already; one matched
//! without a clear lead is kept as a close call, listed for the owner to
//! check; one that can't be matched waits in Needs a match, and is tried
//! again after [`TRY_AGAIN_AFTER`]. The job runs on a schedule, after a library
//! is added or scanned, and when a TMDB connection is added; it finds its
//! own work in the catalog, so a scan needn't tell it.
//!
//! A movie matched takes its credits and age ratings too; a movie matched
//! before those were fetched is asked for again, once, by the same job.
//! Each batch of works matched queues [`artwork::FETCH`], which downloads
//! their chosen pictures and their people's photos into the [`Blobs`]
//! store. A person's biography and dates are fetched when their page is
//! first opened ([`people`]), and an administrator's Fix the match is
//! [`fix`]'s.
//!
//! A library whose language or country changes has its matched works
//! fetched again in it ([`refresh`]).
//!
//! Box sets' parts and pictures are read as their films are matched and
//! refreshed ([`box_sets`]). The titles TMDB relates a movie or show to
//! come with it; those matched before they were kept are asked for by
//! the same job.
//!
//! Not yet: book series, other languages, refreshing on a schedule, a
//! show's other orders (DVD), music and books.

pub mod artwork;
pub mod blobs;
pub mod box_sets;
pub mod clear_up;
pub mod cover;
pub mod fix;
pub mod not_here;
pub mod people;
pub mod picture;
pub mod plate;
pub mod refresh;
mod related;
pub mod resize;
pub mod score;
pub mod shows;
pub mod tmdb_lists;
pub mod tone;
mod webp;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use catalog::{
    Catalog, CatalogError, CloseCall, CopyLengths, MatchCandidate, Metadata, NewArtwork, NewCredit, Rechecked,
    Unmatched, Written,
};
use context::Context;
use futures_util::{StreamExt, stream};
use integrations::{Connections, Health, Role, StoreError};
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Schedule};
use metadata_api::{MetadataProvider, Movie, MovieCandidate, MovieSearch, ProviderError, provider_of};
use uuid::Uuid;

pub use crate::artwork::{
    FETCH, FetchError, Fetched, Fetcher, OUTAGE_IN_A_ROW, OUTAGE_WAIT, keep_picture, picture_client,
};
pub use crate::blobs::Blobs;
pub use crate::clear_up::{CLEAR_UP, ClearUp, Cleared};
pub use crate::refresh::{REFRESH, Refreshed, Refresher};
pub use crate::resize::{Ask, CARD_WIDTHS, Made, Resizer, Want, unchanged};
use crate::score::Decision;
pub use metadata_api::picture_file;

/// The job that matches works not yet identified: its subject is a
/// library's id, or empty for every library.
pub const MATCH: &str = "metadata.match";

/// Subject for matching only the title someone opened.
pub fn match_subject(library: Uuid, work: Uuid) -> String {
    format!("{library}/{work}")
}
/// How often every library is looked at, for works that came meanwhile.
pub const MATCH_EVERY: Duration = Duration::from_secs(5 * 60);
/// How long a work that couldn't be matched waits before it's tried again.
pub const TRY_AGAIN_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Works read from the catalog at a time.
const BATCH: u32 = 32;
/// Works asked of the provider at once; its budget holds the rest.
const AT_ONCE: usize = 8;
/// Candidates kept for Needs a match, and runners-up for a close call.
const CANDIDATES_KEPT: usize = 5;
/// The most candidates scoring alike whose runtimes are asked for, to tell
/// them apart by the copy's.
const RUNTIMES_AT_MOST: usize = 5;
/// How long a work whose candidates tie waits for the probe to read its
/// files, so its runtime can break the tie, before it's matched without.
pub const WAIT_FOR_PROBE: Duration = Duration::from_secs(30 * 60);
/// How long it waits while probing is behind in its library (a first scan,
/// a backlog of [`BEHIND_AT_LEAST`] files): its poster isn't held for a
/// probe far down the line, and a close call settled without the runtime is
/// decided again once it's read (scanning.md#needs-a-match).
pub const WAIT_FOR_PROBE_BEHIND: Duration = Duration::from_secs(2 * 60);
/// Files never probed in a library from which probing is behind.
const BEHIND_AT_LEAST: u32 = 200;

#[derive(Debug, thiserror::Error)]
pub enum MatchError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Connections(#[from] StoreError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

/// What matching or fetching changed in works after their scan, which
/// pages showing them refresh for (the scan's own end came before).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorksChange {
    /// Works in this library were matched, merged, credited, or left in
    /// Needs a match.
    Library(Uuid),
    /// Pictures were fetched for works in these libraries (each once, in
    /// order), and for works in none when `elsewhere`: one change for
    /// all, so pages showing works refresh once.
    Pictures { libraries: Vec<Uuid>, elsewhere: bool },
    /// A box set's name, summary or parts were read from the provider, or
    /// its own picture fetched.
    BoxSet(Uuid),
}

/// Who's told of works' changes.
pub(crate) type Announcer = context::Listeners<WorksChange>;

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matched {
    /// Works that became the provider's.
    pub matched: usize,
    /// Works merged into another with the same id.
    pub merged: usize,
    /// Works left in Needs a match.
    pub waiting: usize,
    /// Works that changed while the provider was asked: left for later.
    pub stale: usize,
    /// Works whose candidates tie, left until the probe has read their
    /// files ([`WAIT_FOR_PROBE`]).
    pub held: usize,
    /// Works matched before that took their credits.
    pub credited: usize,
    /// Close calls decided again now their copy's runtime is known: the
    /// same movie confirmed, kept with what was learned of the runtimes
    /// (none could be taken, or another was but not for the runtime), or
    /// another matched instead (counted in `matched` too).
    pub revisited: usize,
    /// Box sets whose parts, name and pictures were read again.
    pub box_sets: usize,
    /// Works matched before that took the titles the provider relates
    /// them to.
    pub related: usize,
    /// There's no open TMDB connection: nothing was asked.
    pub no_provider: bool,
    /// It stopped early, as asked.
    pub stopped: bool,
    /// The libraries whose works it changed.
    pub libraries: BTreeSet<Uuid>,
}

impl Matched {
    /// Works it changed, in any way.
    fn changes(&self) -> usize {
        self.matched + self.merged + self.waiting + self.credited + self.revisited + self.box_sets + self.related
    }
}

/// Matches works, and runs [`MATCH`] jobs.
pub struct Matcher {
    context: Context,
    catalog: Catalog,
    connections: Connections,
    announcer: Announcer,
    /// Works whose candidates tied while their files were yet to be probed,
    /// at the revision they were read at, when, and their library's wait
    /// then: not searched again until the probe has read them, the wait is
    /// over, or they change.
    held: Mutex<HashMap<Uuid, (i64, i64, i64)>>,
    /// The queue a run is in, while it runs: each batch of works matched
    /// queues fetching their pictures. Let go when the run ends, as the
    /// queue holds the matcher.
    jobs: Mutex<Option<jobs::Jobs>>,
}

/// What the provider said of one work.
enum Outcome {
    /// The movie, the close call it was, if it was one, and whether the
    /// copy's runtime ruled out the movie the work is matched to now (one
    /// decided again; whichever of the candidates it is).
    Found(Box<Movie>, Option<Box<CloseCall>>, bool),
    Waiting(Vec<MatchCandidate>),
    /// Its candidates tie, and its files are yet to be probed: tried again
    /// at the next run.
    Later,
    /// Its answer couldn't be read (logged with why).
    Unreadable,
}

impl Matcher {
    pub fn new(context: Context, catalog: Catalog, connections: Connections) -> Arc<Self> {
        Arc::new(Self {
            context,
            catalog,
            connections,
            announcer: Announcer::default(),
            held: Mutex::default(),
            jobs: Mutex::new(None),
        })
    }

    /// Queues fetching the pictures of a batch of works just matched, so
    /// their posters come while the rest are matched, not after
    /// (catalog.md#artwork). One fetching already queues itself again.
    pub(crate) async fn pictures_due(&self) {
        let jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(jobs) = jobs {
            queue_pictures(&jobs).await;
        }
    }

    /// Each library whose works a run changed, from now on.
    pub fn changes(&self) -> tokio::sync::mpsc::UnboundedReceiver<WorksChange> {
        self.announcer.listen()
    }

    /// Matches what's waiting in `library`, and says so if its works
    /// changed: also when the run ends early, as what it wrote stays.
    async fn match_one(
        &self,
        provider: &dyn MetadataProvider,
        library: Uuid,
        title: Option<Uuid>,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let before = matched.changes();
        let mut result = self.match_in(provider, library, title, stop, matched).await;
        // Then what's related to those matched before it was kept.
        if title.is_none() && result.is_ok() && !matched.stopped {
            result = related::relate_in(&self.catalog, provider, library, stop, matched).await;
        }
        // The box sets its films named are read from the provider, so
        // their parts follow their films (catalog.md#box-sets).
        if title.is_none() {
            let written = &mut matched.box_sets;
            let read = box_sets::fetch_box_sets(&self.catalog, provider, stop, &self.announcer, written);
            match read.await {
                Ok(stopped) => matched.stopped |= stopped,
                Err(err) => tracing::warn!(%library, "box sets can't be read from the provider: {err}"),
            }
        }
        if matched.changes() > before {
            matched.libraries.insert(library);
            self.announcer.send(WorksChange::Library(library));
        }
        // Titles in My List that the works matched now are.
        if let Err(err) = self.catalog.tell_my_list_moves().await {
            tracing::warn!("My List's titles that arrived can't be told: {err}");
        }
        result
    }

    /// The schedule that looks at every library.
    pub fn schedule() -> Schedule {
        Schedule {
            name: MATCH.to_owned(),
            every: MATCH_EVERY,
            kind: MATCH,
            subject: String::new(),
            class: Class::Upkeep,
            check: true,
        }
    }

    async fn provider(&self) -> Result<Option<Arc<dyn MetadataProvider>>, MatchError> {
        Ok(provider(&self.connections).await?)
    }

    /// How long a tie in `library` waits for the probe now: less while
    /// probing is behind there.
    async fn wait_for_probe(&self, library: Uuid) -> Result<i64, MatchError> {
        Ok(match self.catalog.probing_behind(library, BEHIND_AT_LEAST).await? {
            true => context::ms(WAIT_FOR_PROBE_BEHIND),
            false => context::ms(WAIT_FOR_PROBE),
        })
    }

    /// Matches what's waiting in every movie library.
    pub async fn match_all(&self, stop: impl Fn() -> bool) -> Result<Matched, MatchError> {
        let mut matched = Matched::default();
        let Some(provider) = self.provider().await? else {
            matched.no_provider = true;
            return Ok(matched);
        };
        for library in self.catalog.libraries().await? {
            if library.kind == "movies" || library.kind == "shows" {
                self.match_one(provider.as_ref(), library.id, None, &stop, &mut matched).await?;
            }
            if matched.stopped {
                break;
            }
        }
        Ok(matched)
    }

    /// Matches what's waiting in `library`.
    pub async fn match_library(&self, library: Uuid, stop: impl Fn() -> bool) -> Result<Matched, MatchError> {
        self.match_scope(library, None, stop).await
    }

    async fn match_scope(
        &self,
        library: Uuid,
        title: Option<Uuid>,
        stop: impl Fn() -> bool,
    ) -> Result<Matched, MatchError> {
        let mut matched = Matched::default();
        let Some(provider) = self.provider().await? else {
            matched.no_provider = true;
            return Ok(matched);
        };
        self.match_one(provider.as_ref(), library, title, &stop, &mut matched).await?;
        Ok(matched)
    }

    async fn match_in(
        &self,
        provider: &dyn MetadataProvider,
        library: Uuid,
        title: Option<Uuid>,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let Some(detail) = self.catalog.library(library).await? else {
            return Ok(());
        };
        if detail.library.kind == "shows" {
            return self.match_shows(provider, &detail, title, stop, matched).await;
        }
        if detail.library.kind != "movies" {
            return Ok(());
        }
        let language = provider_language(&detail.language, &detail.country);
        let country = detail.country.as_str();
        let tried_before = self.context.now_ms().saturating_sub(context::ms(TRY_AGAIN_AFTER));
        let mut after = None;
        // Ids moving in put on some weren't known: looked for again, once
        // the rest are, by what's left (scanning.md#identifying).
        let mut again = false;
        let mut held_here: HashSet<Uuid> = HashSet::new();
        loop {
            if stop() {
                matched.stopped = true;
                return Ok(());
            }
            let works = match title {
                Some(work) => self.catalog.unmatched_title(library, work, "movie", tried_before).await?,
                None => self.catalog.unmatched_works(library, "movie", tried_before, after, BATCH).await?,
            };
            let Some(last) = works.last() else {
                if std::mem::take(&mut again) {
                    after = None;
                    continue;
                }
                break;
            };
            let found_before = matched.matched + matched.merged;
            after = Some((last.added, last.id));
            // By index, not reference: a closure over a reference isn't
            // general enough for the job's `Send` future.
            let now = Now { at: self.context.now_ms(), wait: self.wait_for_probe(library).await? };
            let (works, language, catalog) = (&works, language.as_str(), &self.catalog);
            let held: HashMap<Uuid, (i64, i64, i64)> = {
                let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                // Those held longer than their own library's wait (or gone
                // meanwhile) go: another library's may be longer.
                held.retain(|_, (_, at, wait)| now.at.saturating_sub(*at) < *wait && *at <= now.at);
                held.clone()
            };
            let held = &held;
            let outcomes: Vec<(usize, Result<Outcome, MatchError>)> = stream::iter(0..works.len())
                .map(|n| async move {
                    match works.get(n) {
                        // Held for the probe still: not asked of the provider again.
                        Some(work) if held.get(&work.id).is_some_and(|(revision, ..)| *revision == work.revision) => {
                            match catalog.copy_lengths(work.id).await {
                                Ok(lengths) if waits_for_probe(&lengths, now) => (n, Ok(Outcome::Later)),
                                Ok(_) => (n, identify(provider, catalog, work, None, language, now).await),
                                Err(err) => (n, Err(err.into())),
                            }
                        }
                        Some(work) => (n, identify(provider, catalog, work, None, language, now).await),
                        None => (n, Ok(Outcome::Waiting(Vec::new()))),
                    }
                })
                .buffer_unordered(AT_ONCE)
                .collect()
                .await;
            // What was found is written before a failure ends the run, so
            // a retry doesn't ask again.
            let mut failed = None;
            for (n, outcome) in outcomes {
                let Some(work) = works.get(n) else { continue };
                {
                    let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                    match &outcome {
                        Ok(Outcome::Later) => {
                            let entry = held.entry(work.id).or_insert((work.revision, now.at, now.wait));
                            (entry.0, entry.2) = (work.revision, now.wait);
                        }
                        _ => {
                            held.remove(&work.id);
                        }
                    }
                }
                match outcome {
                    Ok(Outcome::Found(movie, close, _)) => {
                        let found = Metadata { language: Some(detail.language.clone()), ..metadata(&movie, country) };
                        let written =
                            self.catalog.write_match_with(work, provider.provider(), &found, close.as_deref()).await?;
                        match written {
                            Written::Matched => matched.matched += 1,
                            Written::Merged { .. } => matched.merged += 1,
                            Written::KeptApart => matched.waiting += 1,
                            Written::Stale => matched.stale += 1,
                        }
                    }
                    Ok(Outcome::Later) => matched.held += usize::from(held_here.insert(work.id)),
                    Ok(Outcome::Waiting(none))
                        if none.is_empty() && self.catalog.take_back_ids(work, provider.provider()).await? =>
                    {
                        again = true;
                    }
                    Ok(outcome @ (Outcome::Waiting(_) | Outcome::Unreadable)) => {
                        // An answer that couldn't be read keeps the
                        // candidates an earlier try found.
                        let candidates = match &outcome {
                            Outcome::Waiting(candidates) => Some(candidates.as_slice()),
                            _ => None,
                        };
                        if self.catalog.match_failed(work, provider.provider(), candidates).await? {
                            matched.waiting += 1;
                        } else {
                            matched.stale += 1;
                        }
                    }
                    Err(err) => failed = failed.or(Some(err)),
                }
            }
            if matched.matched + matched.merged > found_before {
                self.pictures_due().await;
            }
            if let Some(err) = failed {
                return Err(err);
            }
            if title.is_some() && !std::mem::take(&mut again) {
                return Ok(());
            }
        }
        if title.is_some() {
            return Ok(());
        }
        self.revisit_in(provider, library, &detail.language, country, stop, matched).await?;
        self.credit_in(provider, library, stop, matched).await
    }

    /// Decides again the close calls in `library` settled without the
    /// copy's runtime while the probe was yet to read its files, now it
    /// has (scanning.md#needs-a-match), as they'd have been decided with
    /// it: the same movie stays (a sure match now, or a close call still),
    /// and another is matched instead, as matching would have.
    async fn revisit_in(
        &self,
        provider: &dyn MetadataProvider,
        library: Uuid,
        library_language: &str,
        country: &str,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let own = provider.provider();
        let language = provider_language(library_language, country);
        let (language, catalog) = (language.as_str(), &self.catalog);
        let mut batches = Batches::default();
        let read = |after| catalog.close_calls_to_revisit(library, after, BATCH);
        let ask = |call: catalog::Revisit| async move {
            let outcome = match call.chosen.as_deref().filter(|_| call.provider == own) {
                Some(chosen) => {
                    // Searched for as it was, its ids from the provider
                    // aside: what its files' names say.
                    let work = Unmatched {
                        id: call.work,
                        kind: "movie".to_owned(),
                        title: call.title.clone(),
                        year: call.year,
                        ids: Vec::new(),
                        revision: call.revision,
                        added: 0,
                    };
                    let now = Now { at: self.context.now_ms(), wait: context::ms(WAIT_FOR_PROBE) };
                    identify(provider, catalog, &work, Some(chosen), language, now).await
                }
                None => Ok(Outcome::Unreadable),
            };
            (call, outcome)
        };
        while let Some(outcomes) = batches.next(stop, matched, read, |call| call.work, ask).await? {
            let mut failed = None;
            for (call, outcome) in outcomes {
                let chosen = call.chosen.as_deref();
                let same = |movie: &Movie| movie.ids.iter().any(|(p, id)| *p == own && Some(id.as_str()) == chosen);
                let (work, revision) = (call.work, call.revision);
                let written = match outcome {
                    Ok(Outcome::Found(movie, close, _)) if same(&movie) => {
                        self.catalog
                            .close_call_rechecked(work, revision, Rechecked::Confirmed(close.as_deref()))
                            .await?
                    }
                    // Another, singled out by the copy's runtime, or taken
                    // over the one matched as the runtime ruled that out: as
                    // matching would have taken it with the runtime known.
                    Ok(Outcome::Found(movie, Some(close), chosen_ruled_out))
                        if by_runtime(&close, chosen_ruled_out) =>
                    {
                        let found =
                            Metadata { language: Some(library_language.to_owned()), ..metadata(&movie, country) };
                        let asked = (call.title.as_str(), call.year);
                        let written =
                            self.catalog.rematch_close_call(work, revision, own, &found, &close, asked).await?;
                        if written == Written::Matched {
                            matched.matched += 1;
                        }
                        written != Written::Stale
                    }
                    // Another, but not for the runtime (the provider's votes
                    // or order moved meanwhile): that's no reason to change
                    // it. What's learned of the runtimes is kept.
                    Ok(Outcome::Found(_, close, _)) => {
                        let known: Vec<MatchCandidate> = close
                            .map(|close| std::iter::once(close.chosen).chain(close.runners_up).collect())
                            .unwrap_or_default();
                        self.catalog.close_call_rechecked(work, revision, Rechecked::Kept(&known)).await?
                    }
                    // Still waiting for the probe: at the next run.
                    Ok(Outcome::Later) => false,
                    // None can be taken now (the runtime rules them all
                    // out, say): it stays, for the owner, with what's learned.
                    Ok(Outcome::Waiting(known)) => {
                        self.catalog.close_call_rechecked(work, revision, Rechecked::Kept(&known)).await?
                    }
                    // Not decided again (another provider's, or an answer
                    // that can't be read): it stays, and isn't counted.
                    Ok(Outcome::Unreadable) => {
                        self.catalog.close_call_rechecked(work, revision, Rechecked::Kept(&[])).await?;
                        false
                    }
                    Err(err) => {
                        failed = failed.or(Some(err));
                        false
                    }
                };
                if written {
                    matched.revisited += 1;
                }
            }
            if let Some(err) = failed {
                return Err(err);
            }
        }
        Ok(())
    }

    /// Asks again for the movies in `library` matched before credits and
    /// age ratings were fetched, and writes what the provider has of them:
    /// each in the language its text is in already, so a work also in a
    /// library of another language keeps it, as a refresh leaves it.
    async fn credit_in(
        &self,
        provider: &dyn MetadataProvider,
        library: Uuid,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let own = provider.provider();
        let mut batches = Batches::default();
        let read = |after| self.catalog.works_without_credits(library, after, BATCH);
        let ask = |work: catalog::WithoutCredits| async move {
            let answer = match work.ids.iter().find(|(p, _)| p == own) {
                Some((_, id)) => provider.movie(id, &provider_language(&work.language, &work.country)).await,
                None => Ok(None),
            };
            (work, answer)
        };
        while let Some(answers) = batches.next(stop, matched, read, |work| work.id, ask).await? {
            let mut failed = None;
            for (work, answer) in answers {
                // Without the movie, it isn't asked again until it's
                // refreshed: written with nothing, as fetched.
                let found = match answer {
                    Ok(Some(movie)) => {
                        Metadata { language: Some(work.language.clone()), ..metadata(&movie, &work.country) }
                    }
                    Ok(None) | Err(ProviderError::Malformed(_)) => {
                        self.catalog.credits_not_found(work.id).await?;
                        continue;
                    }
                    Err(err) => {
                        failed = failed.or(Some(err));
                        continue;
                    }
                };
                match self.catalog.write_metadata(work.id, work.revision, own, &found, false).await? {
                    Written::Matched | Written::KeptApart => matched.credited += 1,
                    Written::Merged { .. } => matched.merged += 1,
                    Written::Stale => {}
                }
            }
            if let Some(err) = failed {
                return Err(err.into());
            }
        }
        Ok(())
    }
}

/// Where a backfill is in what it goes through, a batch at a time: the
/// loop [`Matcher::credit_in`], [`Matcher::revisit_in`] and
/// [`related::relate_in`] share.
#[derive(Default)]
pub(crate) struct Batches {
    /// The last read of the batch before, by its key.
    after: Option<Uuid>,
}

impl Batches {
    /// The next batch of what `read` lists after the last of the one
    /// before (by `key`), [`BATCH`] at most, each with what `ask` answered
    /// of it, [`AT_ONCE`] asked at a time, in the order they came; `None`
    /// once it lists none, or `stop` says so (`matched.stopped`).
    pub(crate) async fn next<W, A, R, F>(
        &mut self,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
        read: impl FnOnce(Option<Uuid>) -> R,
        key: impl Fn(&W) -> Uuid,
        ask: impl Fn(W) -> F,
    ) -> Result<Option<Vec<(W, A)>>, CatalogError>
    where
        R: Future<Output = Result<Vec<W>, CatalogError>>,
        F: Future<Output = (W, A)>,
    {
        if stop() {
            matched.stopped = true;
            return Ok(None);
        }
        let batch = read(self.after).await?;
        let Some(last) = batch.last() else {
            return Ok(None);
        };
        self.after = Some(key(last));
        Ok(Some(stream::iter(batch).map(ask).buffer_unordered(AT_ONCE).collect().await))
    }
}

/// An open TMDB connection, if there's one: the movie libraries'
/// provider (scanning.md#providers). One that isn't offline (its key
/// refused) goes before one that is.
pub async fn provider(connections: &Connections) -> Result<Option<Arc<dyn MetadataProvider>>, StoreError> {
    let mut offline = None;
    for info in connections.store().list().await? {
        if info.integration != "tmdb" || !info.roles.contains(&Role::MetadataProvider) {
            continue;
        }
        let Some(provider) = connections.get(info.id).and_then(|open| provider_of(open.as_ref())) else {
            continue;
        };
        match connections.health().get(info.id) {
            Some(Health::Offline { .. }) => offline = offline.or(Some(provider)),
            _ => return Ok(Some(provider)),
        }
    }
    Ok(offline)
}

/// The language a provider is asked in, as TMDB takes it: the library's
/// language and region, with its country where the tag names no region
/// (`en` and `US` as `en-US`, `zh-Hant` and `TW` as `zh-TW`).
pub fn provider_language(language: &str, country: &str) -> String {
    let mut subtags = language.split('-');
    let primary = subtags.next().unwrap_or_default().to_ascii_lowercase();
    // A region comes before any extension (`u-…`, `x-…`).
    let region = subtags
        .take_while(|s| s.len() > 1)
        .find(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()))
        .map_or_else(|| country.to_ascii_uppercase(), str::to_ascii_uppercase);
    format!("{primary}-{region}")
}

/// Which movie `work` is, and what the provider knows of it. An answer
/// about this work alone that can't be read (or a request refused for it)
/// won't be read on the next try either: the work waits, and is tried again
/// later, rather than holding up every work after it. Only what's wrong
/// with the provider as a whole, or the catalog, fails the run. `chosen` is
/// the provider's id of the one it's matched to now, for a close call
/// decided again: its runtime is asked for whenever it's among those tied.
async fn identify(
    provider: &dyn MetadataProvider,
    catalog: &Catalog,
    work: &Unmatched,
    chosen: Option<&str>,
    language: &str,
    now: Now,
) -> Result<Outcome, MatchError> {
    match find(provider, catalog, work, chosen, language, now).await {
        Err(MatchError::Provider(ProviderError::Malformed(why))) => {
            tracing::warn!(work = %work.id, "the provider's answer can't be read: {why}");
            Ok(Outcome::Unreadable)
        }
        outcome => outcome,
    }
}

async fn find(
    provider: &dyn MetadataProvider,
    catalog: &Catalog,
    work: &Unmatched,
    chosen: Option<&str>,
    language: &str,
    now: Now,
) -> Result<Outcome, MatchError> {
    let own = provider.provider();
    let named = |name: &str| work.ids.iter().find(|(p, _)| p == name).map(|(_, v)| v.as_str());
    // An id from the work's names is taken as certain: looked up, never
    // searched past (scanning.md#identifying).
    let by_id = match (named(own), named("imdb")) {
        (Some(id), _) => Some(Some(id.to_owned())),
        (None, Some(imdb)) => Some(provider.find_movie("imdb", imdb).await?),
        (None, None) => None,
    };
    let (id, close, chosen_ruled_out) = match by_id {
        Some(Some(id)) => (id, None, false),
        // An id the provider doesn't know waits for the owner.
        Some(None) => return Ok(Outcome::Waiting(Vec::new())),
        None => match search(provider, catalog, work, chosen, language, now).await? {
            Searched::Found { id, close, chosen_ruled_out } => (id, close, chosen_ruled_out),
            Searched::Waiting(candidates) => return Ok(Outcome::Waiting(candidates)),
            Searched::Later => return Ok(Outcome::Later),
        },
    };
    Ok(match provider.movie(&id, language).await? {
        Some(movie) => Outcome::Found(Box::new(movie), close, chosen_ruled_out),
        None => Outcome::Waiting(Vec::new()),
    })
}

/// The time a run reads works at, and how long a tie waits for the probe
/// in their library then, both in milliseconds.
#[derive(Debug, Clone, Copy)]
struct Now {
    at: i64,
    wait: i64,
}

/// Whether a work whose candidates tie waits for the probe: none of its
/// copies has a duration yet, one of its files will be probed, and that
/// file's copy arrived within the wait of `now` ([`WAIT_FOR_PROBE`], or
/// [`WAIT_FOR_PROBE_BEHIND`]); one that seems to have arrived later than
/// now, the clock gone back, isn't waited for.
fn waits_for_probe(lengths: &CopyLengths, now: Now) -> bool {
    lengths.durations.is_empty()
        && lengths.probing_since.is_some_and(|since| since <= now.at && now.at.saturating_sub(since) < now.wait)
}

/// Whether deciding a close call again with the copy's runtime took
/// another movie for the runtime: settled by it, or over the one matched,
/// which the runtime ruled out (`chosen_ruled_out`, known of every
/// candidate, not only the runners-up kept).
fn by_runtime(close: &CloseCall, chosen_ruled_out: bool) -> bool {
    close.settled == score::Settled::Runtime.name() || chosen_ruled_out
}

/// What a search found.
enum Searched {
    /// The provider's id of the one to take; the close call it was, if it
    /// was one; and whether the copy's runtime ruled out the one matched
    /// now, decided again.
    Found { id: String, close: Option<Box<CloseCall>>, chosen_ruled_out: bool },
    /// None can be taken: the best candidates.
    Waiting(Vec<MatchCandidate>),
    /// Candidates tie, and the probe is yet to read the copy: later.
    Later,
}

/// Searches for `work` by its title and year, and decides which candidate
/// it is (scanning.md#identifying): a sure match from the search by its
/// year is taken at once; otherwise it's searched again without the year,
/// and candidates that score alike are told apart by the copy's duration
/// (asking the provider for their runtimes), their votes, popularity and
/// order. A tie for a work with a file the probe is yet to read, whose copy
/// arrived within the wait of `now`, waits for the probe. `chosen`, the one
/// a close call decided again is matched to, has its runtime asked for
/// whenever it's tied, however many are.
async fn search(
    provider: &dyn MetadataProvider,
    catalog: &Catalog,
    work: &Unmatched,
    chosen: Option<&str>,
    language: &str,
    now: Now,
) -> Result<Searched, MatchError> {
    let year = work.year.and_then(|y| i32::try_from(y).ok());
    let mut search = MovieSearch { title: work.title.clone(), year, language: language.to_owned() };
    let mut candidates = provider.search_movies(&search).await?;
    let unknown = |_: &str| None;
    if let Decision::Take(found) = score::decide(&work.title, year, &candidates, score::Known::default(), &unknown) {
        return Ok(Searched::Found { id: found.id.clone(), close: None, chosen_ruled_out: false });
    }
    // A search by the year misses a release a year off, and the namesakes
    // that make it a close call: once more without it.
    if year.is_some() {
        search.year = None;
        for candidate in provider.search_movies(&search).await? {
            if !candidates.iter().any(|known| known.id == candidate.id) {
                candidates.push(candidate);
            }
        }
    }
    // A tie is told apart by the runtime where the copy's is known: the
    // probe may not have read its files yet. Only the runtime is asked
    // for: the one taken is asked for whole after.
    let mut known: HashMap<String, u32> = HashMap::new();
    let tied = score::tied(&work.title, year, &candidates);
    let lengths = if tied.is_empty() { CopyLengths::default() } else { catalog.copy_lengths(work.id).await? };
    if waits_for_probe(&lengths, now) {
        return Ok(Searched::Later);
    }
    let durations = lengths.durations;
    if !durations.is_empty() {
        let past_the_most = tied.iter().skip(RUNTIMES_AT_MOST).filter(|c| Some(c.id.as_str()) == chosen);
        for candidate in tied.iter().take(RUNTIMES_AT_MOST).chain(past_the_most) {
            match provider.movie_runtime(&candidate.id, language).await {
                Ok(Some(minutes)) => {
                    known.insert(candidate.id.clone(), minutes);
                }
                // Its runtime isn't known, then.
                Ok(None) | Err(ProviderError::Malformed(_)) => {}
                Err(err) => return Err(err.into()),
            }
        }
    }
    let runtime = |id: &str| known.get(id).copied();
    let copy = score::Known { durations: &durations };
    let agrees = |c: &MovieCandidate| {
        runtime(&c.id)
            .filter(|_| !durations.is_empty())
            .map(|minutes| durations.iter().any(|ms| score::runtime_near(*ms, minutes)))
    };
    let ruling = score::RuledOut::of(&work.title, year, &candidates, &|c| agrees(c));
    // Kept with its runtime, whether it agrees, and whether that ruled it
    // out.
    let kept = |s: &score::Scored<'_>| MatchCandidate {
        runtime_agrees: agrees(s.candidate),
        ruled_out: ruling.rules_out(&s.candidate.id),
        ..candidate_with(s, runtime(&s.candidate.id))
    };
    let found = match score::decide(&work.title, year, &candidates, copy, &runtime) {
        Decision::Take(found) => (found.id.clone(), None),
        Decision::Close(found, call) => {
            let close = CloseCall {
                settled: call.settled.name().to_owned(),
                chosen: kept(&score::explained(&work.title, year, found)),
                runners_up: call.runners_up.iter().take(CANDIDATES_KEPT).map(kept).collect(),
                // Settled without the runtime, as the probe was yet to
                // read it: decided again once it has.
                revisit: durations.is_empty() && call.settled.without_runtime(),
            };
            (found.id.clone(), Some(Box::new(close)))
        }
        Decision::Unsure(scored) => {
            return Ok(Searched::Waiting(scored.iter().take(CANDIDATES_KEPT).map(kept).collect()));
        }
    };
    let chosen_ruled_out = chosen.is_some_and(|chosen| ruling.rules_out(chosen));
    Ok(Searched::Found { id: found.0, close: found.1, chosen_ruled_out })
}

/// A scored candidate, as the catalog keeps it for Needs a match, with its
/// runtime in minutes where it was asked for.
fn candidate_with(scored: &score::Scored<'_>, runtime: Option<u32>) -> MatchCandidate {
    MatchCandidate {
        votes: Some(i64::from(scored.candidate.votes)),
        runtime: runtime.map(i64::from),
        runtime_agrees: None,
        ruled_out: false,
        id: scored.candidate.id.clone(),
        title: scored.candidate.title.clone(),
        year: scored.candidate.year.map(i64::from),
        score: i64::from(score::percent(scored.score)),
        poster: scored.candidate.poster.clone(),
        reasons: scored
            .reasons
            .iter()
            .map(|r| catalog::MatchReason {
                kind: r.name().to_owned(),
                good: r.good(),
                years_off: r.years_off().map(i64::from),
            })
            .collect(),
    }
}

/// The age rating a provider's work takes in `country`, with the country
/// it was given in: `country`'s, else another's ([`catalog::ratings::choose`]).
pub(crate) fn choose_rating(ratings: &[(String, String)], country: &str, kind: &str) -> Option<(String, String)> {
    catalog::ratings::choose(ratings, country, kind, |(c, _)| Some(c.as_str()), |(_, r)| r.as_str()).cloned()
}

/// A provider's movie, as the catalog writes it, with its age rating in
/// `country`, or another country's when it has none there.
pub fn metadata(movie: &Movie, country: &str) -> Metadata {
    Metadata {
        ids: movie.ids.iter().map(|(provider, id)| ((*provider).to_owned(), id.clone())).collect(),
        title: movie.title.clone(),
        original_title: movie.original_title.clone(),
        original_language: movie.original_language.clone(),
        summary: movie.summary.clone(),
        tagline: movie.tagline.clone(),
        date: movie.date.clone(),
        year: movie.year.map(i64::from),
        runtime: movie.runtime.map(|minutes| i64::from(minutes) * 60_000),
        genres: movie.genres.clone(),
        studios: movie.studios.clone(),
        countries: movie.countries.clone(),
        rating: movie.rating,
        votes: movie.votes.map(i64::from),
        artwork: movie
            .pictures
            .iter()
            .map(|p| NewArtwork {
                kind: p.kind.to_owned(),
                url: p.url.clone(),
                language: p.language.clone(),
                tier: p.tier,
            })
            .collect(),
        content_rating: choose_rating(&movie.content_ratings, country, "movie"),
        rating_wanted: Some(country.to_owned()),
        content_ratings: movie.content_ratings.clone(),
        credits: movie
            .credits
            .iter()
            .map(|c| NewCredit {
                person: c.person.clone(),
                name: c.name.clone(),
                role: c.role.to_owned(),
                character: c.character.clone(),
                order: i64::from(c.order),
                photo_url: c.photo.clone(),
            })
            .collect(),
        language: None,
        box_set: movie.collection.as_ref().map(|(id, title)| catalog::BoxSet {
            provider: movie.ids.first().map_or("tmdb", |(provider, _)| *provider).to_owned(),
            id: id.clone(),
            title: title.clone(),
        }),
        related: related::of(movie.related.as_ref()),
    }
}

/// Queues matching for `library`: `Waiting` when someone asked.
pub async fn queue(jobs: &jobs::Jobs, library: Uuid, class: Class) -> Result<(), db::DbError> {
    jobs.queue(MATCH, &library.to_string(), class, class == Class::Waiting).await
}

/// Queues matching for every library, as when a provider is added or
/// changed, and wakes each library's refresh that waits for one
/// ([`refresh`]).
pub async fn queue_all(jobs: &jobs::Jobs, class: Class) -> Result<(), db::DbError> {
    jobs.queue(MATCH, "", class, class == Class::Waiting).await?;
    jobs.hurry(REFRESH, None).await?;
    Ok(())
}

/// Queues fetching pictures, unless it's waiting out a wait of its own
/// (its servers down, or a failure to try again later): queuing it would
/// end the wait, and the pictures are fetched when it's over.
pub async fn queue_pictures(jobs: &jobs::Jobs) {
    let subject = [String::new()];
    // Due first: a run that ends between the two reads is then taken as
    // not waiting, and queued.
    let waiting = match jobs.due(artwork::FETCH, &subject).await {
        Ok(due) if due.is_empty() => jobs.queued(artwork::FETCH, &subject).await.map(|queued| !queued.is_empty()),
        Ok(_) => Ok(false),
        Err(err) => Err(err),
    };
    let waiting = match waiting {
        Ok(waiting) => waiting,
        Err(err) => {
            tracing::warn!("fetching pictures can't be queued: {err}");
            return;
        }
    };
    if !waiting && let Err(err) = artwork::queue(jobs, Class::New).await {
        tracing::warn!("fetching pictures can't be queued: {err}");
    }
}

/// A match run's line for its record: what became of titles besides those
/// matched, which it counts, and of box sets, which aren't titles.
fn match_summary(m: &Matched) -> String {
    let parts = [
        (m.matched, "matched"),
        (m.merged, "merged"),
        (m.waiting, "in Needs a match"),
        (m.held, "held for a look"),
        (m.credited, "credited"),
        (m.revisited, "looked at again"),
        (m.related, "given related titles"),
    ];
    let said: Vec<String> =
        parts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| jobs::counted(*n as u64, what, what)).collect();
    let titles = (!said.is_empty()).then(|| format!("Titles: {}", said.join(", ")));
    let sets = (m.box_sets > 0).then(|| box_sets_summary(m.box_sets));
    titles.into_iter().chain(sets).collect::<Vec<_>>().join("; ")
}

/// What a run did to box sets: "2 box sets read again".
fn box_sets_summary(sets: usize) -> String {
    jobs::counted(sets as u64, "box set read again", "box sets read again")
}

impl Handler for Matcher {
    fn kind(&self) -> &'static str {
        MATCH
    }

    /// One run at a time, so two never ask the provider for the same works.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(MATCH, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let stop = || job.should_stop();
            let result = if job.subject.is_empty() {
                *self.jobs.lock().unwrap_or_else(PoisonError::into_inner) = Some(job.jobs().clone());
                let result = self.match_all(stop).await;
                self.jobs.lock().unwrap_or_else(PoisonError::into_inner).take();
                result
            } else {
                let (library, title) = match job.subject.split_once('/') {
                    Some((library, work)) => {
                        (library, Some(work.parse().map_err(|_| JobError::give_up("invalid work id"))?))
                    }
                    None => (job.subject.as_str(), None),
                };
                let Ok(library) = library.parse::<Uuid>() else {
                    return Err(JobError::give_up("the subject isn't a library's id"));
                };
                *self.jobs.lock().unwrap_or_else(PoisonError::into_inner) = Some(job.jobs().clone());
                let result = self.match_scope(library, title, stop).await;
                self.jobs.lock().unwrap_or_else(PoisonError::into_inner).take();
                result
            };
            let matched = match result {
                Ok(matched) => matched,
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            job.done((matched.matched + matched.merged) as u64);
            if matched.changes() == 0 && !matched.stopped {
                job.nothing_to_do();
            }
            if matched.changes() > 0 {
                job.summary(match_summary(&matched));
                tracing::info!(
                    subject = job.subject,
                    matched = matched.matched,
                    merged = matched.merged,
                    waiting = matched.waiting,
                    stale = matched.stale,
                    held = matched.held,
                    credited = matched.credited,
                    revisited = matched.revisited,
                    "works were matched"
                );
            }
            // The works matched have pictures to fetch, and people's photos:
            // queued again, for the credits and box sets read after them.
            if matched.matched + matched.merged + matched.credited + matched.box_sets > 0 {
                queue_pictures(job.jobs()).await;
            }
            if matched.stopped {
                // Nothing to go on from: what was matched is out of the
                // way of the next run.
                job.checkpoint(b"").await?;
                return Ok(Done::Stopped);
            }
            Ok(Done::Finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_runs_line_keeps_titles_and_box_sets_apart() {
        let run = |matched| match_summary(&matched);
        assert_eq!(
            run(Matched { waiting: 1, credited: 1234, ..Matched::default() }),
            "Titles: 1 in Needs a match, 1,234 credited"
        );
        assert_eq!(
            run(Matched { related: 2, box_sets: 1, ..Matched::default() }),
            "Titles: 2 given related titles; 1 box set read again"
        );
        assert_eq!(run(Matched { box_sets: 3, ..Matched::default() }), "3 box sets read again");
    }

    #[test]
    fn a_close_call_decided_again_takes_another_only_for_the_runtime() {
        let call = |settled: &str| CloseCall { settled: settled.into(), ..CloseCall::default() };
        assert!(by_runtime(&call("runtime"), false));
        // The one matched was ruled out by the runtime, kept among the
        // runners-up or not; another won by votes.
        assert!(by_runtime(&call("votes"), true));
        // The votes moved, and the runtime said nothing of the one matched.
        assert!(!by_runtime(&call("votes"), false));
        assert!(!by_runtime(&call("popularity"), false));
    }

    #[test]
    fn the_provider_is_asked_in_the_librarys_language_and_country() {
        assert_eq!(provider_language("en", "US"), "en-US");
        assert_eq!(provider_language("pt-BR", "PT"), "pt-BR");
        assert_eq!(provider_language("zh-Hant", "TW"), "zh-TW");
        assert_eq!(provider_language("sr-Latn-RS", "BA"), "sr-RS");
        assert_eq!(provider_language("en-u-ca-gregory", "GB"), "en-GB");
        assert_eq!(provider_language("de-x-ch", "DE"), "de-DE");
    }
}
