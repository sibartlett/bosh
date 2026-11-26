//! Metadata ([scanning.md](../../../specs/scanning.md#identifying)): telling
//! which work a copy is, by the provider's ids or by searching, and
//! fetching what the provider knows of it (steps 6 and 7 of
//! scanning.md#a-files-way-in).
//!
//! So far, movies on TMDB. The [`MATCH`] job finds a movie library's works
//! that a scan added as not yet identified and matches each: by an id its
//! names gave (TMDB's, or IMDb's looked up), else by searching for its
//! title and year ([`score`]). A work matched takes the provider's ids and
//! metadata, or merges into the work that has them already; one that
//! can't be matched on its own waits in Needs a match, and is tried again
//! after [`TRY_AGAIN_AFTER`]. The job runs on a schedule, after a library
//! is added or scanned, and when a TMDB connection is added; it finds its
//! own work in the catalog, so a scan needn't tell it.
//!
//! A movie matched takes its credits and age ratings too; a movie matched
//! before those were fetched is asked for again, once, by the same job.
//! A run that matched works queues [`artwork::FETCH`], which downloads
//! their chosen pictures and their people's photos into the [`Blobs`]
//! store. A person's biography and dates are fetched when their page is
//! first opened ([`people`]), and an administrator's Fix the match is
//! [`fix`]'s.
//!
//! A library whose language or country changes has its matched works
//! fetched again in it ([`refresh`]).
//!
//! Not yet: collections, other languages, refreshing on a schedule, and
//! shows, music and books.

pub mod artwork;
pub mod blobs;
pub mod fix;
pub mod people;
pub mod picture;
pub mod refresh;
pub mod score;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, CatalogError, MatchCandidate, Metadata, NewArtwork, NewCredit, Unmatched, Written};
use context::Context;
use futures_util::{StreamExt, stream};
use integrations::{Connections, Health, Role, StoreError};
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Schedule};
use metadata_api::{MetadataProvider, Movie, MovieSearch, ProviderError, provider_of};
use uuid::Uuid;

pub use crate::artwork::{FETCH, FetchError, Fetched, Fetcher, keep_picture, picture_client};
pub use crate::blobs::Blobs;
pub use crate::refresh::{REFRESH, Refreshed, Refresher};
use crate::score::Decision;
pub use metadata_api::picture_file;

/// The job that matches works not yet identified: its subject is a
/// library's id, or empty for every library.
pub const MATCH: &str = "metadata.match";
/// How often every library is looked at, for works that came meanwhile.
pub const MATCH_EVERY: Duration = Duration::from_secs(5 * 60);
/// How long a work that couldn't be matched waits before it's tried again.
pub const TRY_AGAIN_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Works read from the catalog at a time.
const BATCH: u32 = 32;
/// Works asked of the provider at once; its budget holds the rest.
const AT_ONCE: usize = 8;
/// Candidates kept for Needs a match.
const CANDIDATES_KEPT: usize = 5;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorksChange {
    /// Works in this library were matched, merged, credited, or left in
    /// Needs a match.
    Library(Uuid),
    /// Pictures were fetched, for works in any library.
    Pictures,
}

/// Who's told of works' changes. Each listener has its own queue without
/// a limit; one that's gone is let go.
#[derive(Default)]
pub(crate) struct Announcer(Mutex<Vec<tokio::sync::mpsc::UnboundedSender<WorksChange>>>);

impl Announcer {
    pub(crate) fn listen(&self) -> tokio::sync::mpsc::UnboundedReceiver<WorksChange> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(sender);
        receiver
    }

    pub(crate) fn send(&self, change: WorksChange) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).retain(|listener| listener.send(change).is_ok());
    }
}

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
    /// Works matched before that took their credits.
    pub credited: usize,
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
        self.matched + self.merged + self.waiting + self.credited
    }
}

/// Matches works, and runs [`MATCH`] jobs.
pub struct Matcher {
    context: Context,
    catalog: Catalog,
    connections: Connections,
    announcer: Announcer,
}

/// What the provider said of one work.
enum Outcome {
    Found(Box<Movie>),
    Waiting(Vec<MatchCandidate>),
    /// Its answer couldn't be read (logged with why).
    Unreadable,
}

impl Matcher {
    pub fn new(context: Context, catalog: Catalog, connections: Connections) -> Arc<Self> {
        Arc::new(Self { context, catalog, connections, announcer: Announcer::default() })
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
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let before = matched.changes();
        let result = self.match_in(provider, library, stop, matched).await;
        if matched.changes() > before {
            matched.libraries.insert(library);
            self.announcer.send(WorksChange::Library(library));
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
        }
    }

    async fn provider(&self) -> Result<Option<Arc<dyn MetadataProvider>>, MatchError> {
        Ok(provider(&self.connections).await?)
    }

    /// Matches what's waiting in every movie library.
    pub async fn match_all(&self, stop: impl Fn() -> bool) -> Result<Matched, MatchError> {
        let mut matched = Matched::default();
        let Some(provider) = self.provider().await? else {
            matched.no_provider = true;
            return Ok(matched);
        };
        for library in self.catalog.libraries().await? {
            if library.kind == "movies" {
                self.match_one(provider.as_ref(), library.id, &stop, &mut matched).await?;
            }
            if matched.stopped {
                break;
            }
        }
        Ok(matched)
    }

    /// Matches what's waiting in `library`.
    pub async fn match_library(&self, library: Uuid, stop: impl Fn() -> bool) -> Result<Matched, MatchError> {
        let mut matched = Matched::default();
        let Some(provider) = self.provider().await? else {
            matched.no_provider = true;
            return Ok(matched);
        };
        self.match_one(provider.as_ref(), library, &stop, &mut matched).await?;
        Ok(matched)
    }

    async fn match_in(
        &self,
        provider: &dyn MetadataProvider,
        library: Uuid,
        stop: &impl Fn() -> bool,
        matched: &mut Matched,
    ) -> Result<(), MatchError> {
        let Some(detail) = self.catalog.library(library).await? else {
            return Ok(());
        };
        if detail.library.kind != "movies" {
            return Ok(());
        }
        let language = provider_language(&detail.language, &detail.country);
        let country = detail.country.as_str();
        let tried_before = self.now_ms().saturating_sub(i64::try_from(TRY_AGAIN_AFTER.as_millis()).unwrap_or(0));
        let mut after = None;
        loop {
            if stop() {
                matched.stopped = true;
                return Ok(());
            }
            let works = self.catalog.unmatched_works(library, "movie", tried_before, after, BATCH).await?;
            let Some(last) = works.last() else {
                break;
            };
            after = Some((last.added, last.id));
            // By index, not reference: a closure over a reference isn't
            // general enough for the job's `Send` future.
            let (works, language) = (&works, language.as_str());
            let outcomes: Vec<(usize, Result<Outcome, ProviderError>)> = stream::iter(0..works.len())
                .map(|n| async move {
                    match works.get(n) {
                        Some(work) => (n, identify(provider, work, language).await),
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
                match outcome {
                    Ok(Outcome::Found(movie)) => {
                        let found = Metadata { language: Some(detail.language.clone()), ..metadata(&movie, country) };
                        let written = self.catalog.write_match(work, provider.provider(), &found).await?;
                        match written {
                            Written::Matched => matched.matched += 1,
                            Written::Merged { .. } => matched.merged += 1,
                            Written::KeptApart => matched.waiting += 1,
                            Written::Stale => matched.stale += 1,
                        }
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
            if let Some(err) = failed {
                return Err(err.into());
            }
        }
        self.credit_in(provider, library, stop, matched).await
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
        let mut after = None;
        loop {
            if stop() {
                matched.stopped = true;
                return Ok(());
            }
            let works = self.catalog.works_without_credits(library, after, BATCH).await?;
            let Some(last) = works.last() else {
                return Ok(());
            };
            after = Some(last.id);
            let works = &works;
            let answers: Vec<(usize, Result<Option<Movie>, ProviderError>)> = stream::iter(0..works.len())
                .map(|n| async move {
                    let Some(work) = works.get(n) else { return (n, Ok(None)) };
                    match work.ids.iter().find(|(p, _)| p == own) {
                        Some((_, id)) => {
                            (n, provider.movie(id, &provider_language(&work.language, &work.country)).await)
                        }
                        None => (n, Ok(None)),
                    }
                })
                .buffer_unordered(AT_ONCE)
                .collect()
                .await;
            let mut failed = None;
            for (n, answer) in answers {
                let Some(work) = works.get(n) else { continue };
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
    }

    fn now_ms(&self) -> i64 {
        let since = self.context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default();
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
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

/// Whether a TMDB connection is saved as a metadata provider, open or
/// not: one that isn't open yet (the server starting, or it couldn't open
/// and is tried again) will be.
pub async fn provider_saved(connections: &Connections) -> Result<bool, StoreError> {
    Ok(connections
        .store()
        .list()
        .await?
        .iter()
        .any(|info| info.integration == "tmdb" && info.roles.contains(&Role::MetadataProvider)))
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
/// with the provider as a whole fails the run.
async fn identify(provider: &dyn MetadataProvider, work: &Unmatched, language: &str) -> Result<Outcome, ProviderError> {
    match find(provider, work, language).await {
        Err(ProviderError::Malformed(why)) => {
            tracing::warn!(work = %work.id, "the provider's answer can't be read: {why}");
            Ok(Outcome::Unreadable)
        }
        outcome => outcome,
    }
}

async fn find(provider: &dyn MetadataProvider, work: &Unmatched, language: &str) -> Result<Outcome, ProviderError> {
    let own = provider.provider();
    let named = |name: &str| work.ids.iter().find(|(p, _)| p == name).map(|(_, v)| v.as_str());
    // An id from the work's names is taken as certain: looked up, never
    // searched past (scanning.md#identifying).
    let by_id = match (named(own), named("imdb")) {
        (Some(id), _) => Some(Some(id.to_owned())),
        (None, Some(imdb)) => Some(provider.find_movie("imdb", imdb).await?),
        (None, None) => None,
    };
    let id = match by_id {
        Some(Some(id)) => id,
        // An id the provider doesn't know waits for the owner.
        Some(None) => return Ok(Outcome::Waiting(Vec::new())),
        None => match search(provider, work, language).await? {
            Ok(id) => id,
            Err(candidates) => return Ok(Outcome::Waiting(candidates)),
        },
    };
    Ok(match provider.movie(&id, language).await? {
        Some(movie) => Outcome::Found(Box::new(movie)),
        None => Outcome::Waiting(Vec::new()),
    })
}

/// Searches for `work` by its title and year: the provider's id of the one
/// candidate that stands out, or the best candidates.
async fn search(
    provider: &dyn MetadataProvider,
    work: &Unmatched,
    language: &str,
) -> Result<Result<String, Vec<MatchCandidate>>, ProviderError> {
    let year = work.year.and_then(|y| i32::try_from(y).ok());
    let mut search = MovieSearch { title: work.title.clone(), year, language: language.to_owned() };
    let mut candidates = provider.search_movies(&search).await?;
    if let Decision::Take(found) = score::decide(&work.title, year, &candidates) {
        return Ok(Ok(found.id.clone()));
    }
    // A search by the year misses a release a year off, and the namesakes
    // that make it unsure: once more without it.
    if year.is_some() {
        search.year = None;
        for candidate in provider.search_movies(&search).await? {
            if !candidates.iter().any(|known| known.id == candidate.id) {
                candidates.push(candidate);
            }
        }
    }
    Ok(match score::decide(&work.title, year, &candidates) {
        Decision::Take(found) => Ok(found.id.clone()),
        Decision::Unsure(scored) => Err(scored.into_iter().take(CANDIDATES_KEPT).map(|s| candidate(&s)).collect()),
    })
}

/// A scored candidate, as the catalog keeps it for Needs a match.
fn candidate(scored: &score::Scored<'_>) -> MatchCandidate {
    MatchCandidate {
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

/// A provider's movie, as the catalog writes it, with its age rating in
/// `country`.
pub fn metadata(movie: &Movie, country: &str) -> Metadata {
    Metadata {
        ids: movie.ids.iter().map(|(provider, id)| ((*provider).to_owned(), id.clone())).collect(),
        title: movie.title.clone(),
        original_title: movie.original_title.clone(),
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
            .map(|p| NewArtwork { kind: p.kind.to_owned(), url: p.url.clone(), language: p.language.clone() })
            .collect(),
        content_rating: movie
            .content_ratings
            .iter()
            .find(|(c, _)| c == country)
            .map(|(c, rating)| (c.clone(), rating.clone())),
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
                self.match_all(stop).await
            } else {
                let Ok(library) = job.subject.parse::<Uuid>() else {
                    return Err(JobError::give_up("the subject isn't a library's id"));
                };
                self.match_library(library, stop).await
            };
            let matched = match result {
                Ok(matched) => matched,
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            if matched.matched + matched.merged + matched.waiting + matched.credited > 0 {
                tracing::info!(
                    subject = job.subject,
                    matched = matched.matched,
                    merged = matched.merged,
                    waiting = matched.waiting,
                    stale = matched.stale,
                    credited = matched.credited,
                    "works were matched"
                );
            }
            // The works matched have pictures to fetch, and people's photos.
            if matched.matched + matched.merged + matched.credited > 0
                && let Err(err) = job.queue(artwork::FETCH, "", Class::New).await
            {
                tracing::warn!("fetching pictures can't be queued: {err}");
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
    fn the_provider_is_asked_in_the_librarys_language_and_country() {
        assert_eq!(provider_language("en", "US"), "en-US");
        assert_eq!(provider_language("pt-BR", "PT"), "pt-BR");
        assert_eq!(provider_language("zh-Hant", "TW"), "zh-TW");
        assert_eq!(provider_language("sr-Latn-RS", "BA"), "sr-RS");
        assert_eq!(provider_language("en-u-ca-gregory", "GB"), "en-GB");
        assert_eq!(provider_language("de-x-ch", "DE"), "de-DE");
    }
}
