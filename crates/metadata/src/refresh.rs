//! Refreshing a library's matched works (catalog.md#refreshing): the
//! [`REFRESH`] job asks the provider again for each work in a library
//! that's matched to it, in the library's language and country, and
//! writes what it says as a refresh does
//! ([`Catalog::write_metadata`](catalog::Catalog::write_metadata)): what
//! came from elsewhere, and what the owner set, stays.
//!
//! So far it's queued when a library's language or country changes, its
//! own or the server's it follows, so the works matched already follow it
//! (titles, summaries, age ratings, which pictures are best) and not only
//! those waiting for a match. It's Upkeep, as refreshes are
//! (overview.md#work-and-the-scheduler): it gives way to anyone waiting,
//! and goes on from where it stopped. A work also in a library of
//! another language or country is left as it is, as its text is one row
//! for both. Without a provider to ask, the run waits, keeping where it
//! got to, until one is added or changed ([`crate::queue_all`] hurries
//! it) or one saved opens ([`hurry_when_a_provider_opens`]), or a week as
//! a backstop. Not yet: refreshing on a schedule, or when asked.

use std::sync::Arc;

use catalog::{Catalog, CatalogError, MatchedWork, Metadata, Written};
use futures_util::{StreamExt, stream};
use integrations::{Connections, Health, HealthChange, Role, StoreError};
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError};
use metadata_api::{MetadataProvider, Movie, ProviderError};
use uuid::Uuid;

use crate::{Announcer, WorksChange, artwork};

/// The job that refreshes a library's matched works; its subject is the
/// library's id.
pub const REFRESH: &str = "metadata.refresh";
/// Works read from the catalog at a time.
const BATCH: u32 = 32;
/// How long a run that found no provider to ask waits to try again, if
/// adding one ([`crate::queue_all`]) or one opening
/// ([`hurry_when_a_provider_opens`]) doesn't wake it first.
pub const NO_PROVIDER_WAIT: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);
/// Works asked of the provider at once; its budget holds the rest.
const AT_ONCE: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum RefreshError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Connections(#[from] StoreError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refreshed {
    /// Works written again.
    pub refreshed: usize,
    /// Works merged with another holding one of their ids.
    pub merged: usize,
    /// Works the provider has nothing for now, or whose answer couldn't
    /// be read: kept as they are.
    pub kept: usize,
    /// Works that changed while the provider was asked: left for later.
    pub stale: usize,
    /// The last work done, in the order of their ids: where a run that
    /// stopped goes on from.
    pub last: Option<Uuid>,
    /// The language and country asked in: a run that stopped goes on only
    /// in the same, and starts again in another.
    pub asked_in: String,
    /// Box sets whose parts, name and pictures were read again.
    pub box_sets: usize,
    /// There's no open TMDB connection: nothing was asked.
    pub no_provider: bool,
    /// It stopped early, as asked.
    pub stopped: bool,
}

impl Refreshed {
    /// Where a run that stopped goes on from: its last work, and the
    /// language and country it asked in.
    pub fn checkpoint(&self) -> Option<Vec<u8>> {
        let last = self.last?;
        Some([last.as_bytes().as_slice(), self.asked_in.as_bytes()].concat())
    }
}

/// Refreshes works, and runs [`REFRESH`] jobs.
pub struct Refresher {
    catalog: Catalog,
    connections: Connections,
    announcer: Announcer,
}

impl Refresher {
    pub fn new(catalog: Catalog, connections: Connections) -> Arc<Self> {
        Arc::new(Self { catalog, connections, announcer: Announcer::default() })
    }

    /// Each library whose works a run changed, from now on.
    pub fn changes(&self) -> tokio::sync::mpsc::UnboundedReceiver<WorksChange> {
        self.announcer.listen()
    }

    /// Refreshes the works matched in `library` into `refreshed`, going on
    /// from `checkpoint` (a run's that stopped, [`Refreshed::checkpoint`])
    /// if it was in the same language and country. What was written stays
    /// written when a provider's failure ends the run: `refreshed` says how
    /// far it got, and the library's works are said to have changed if
    /// any did, as pages showing them refresh.
    pub async fn refresh_library(
        &self,
        library: Uuid,
        checkpoint: Option<&[u8]>,
        stop: impl Fn() -> bool,
        refreshed: &mut Refreshed,
    ) -> Result<(), RefreshError> {
        let before = refreshed.refreshed + refreshed.merged + refreshed.box_sets;
        let result = self.refresh_in(library, checkpoint, stop, refreshed).await;
        if refreshed.refreshed + refreshed.merged + refreshed.box_sets > before {
            self.announcer.send(WorksChange::Library(library));
        }
        result
    }

    async fn refresh_in(
        &self,
        library: Uuid,
        checkpoint: Option<&[u8]>,
        stop: impl Fn() -> bool,
        refreshed: &mut Refreshed,
    ) -> Result<(), RefreshError> {
        let Some(detail) = self.catalog.library(library).await? else {
            return Ok(());
        };
        if detail.library.kind != "movies" {
            return Ok(());
        }
        let Some(provider) = crate::provider(&self.connections).await? else {
            refreshed.no_provider = true;
            return Ok(());
        };
        let provider = provider.as_ref();
        let language = crate::provider_language(&detail.language, &detail.country);
        let country = detail.country.as_str();
        refreshed.asked_in = format!("{language} {country}");
        refreshed.last = checkpoint.and_then(|c| c.split_at_checked(16)).and_then(|(last, asked_in)| {
            (asked_in == refreshed.asked_in.as_bytes()).then(|| Uuid::from_slice(last).ok()).flatten()
        });
        loop {
            if stop() {
                refreshed.stopped = true;
                return Ok(());
            }
            let works = self.catalog.matched_works(library, "movie", refreshed.last, BATCH).await?;
            let Some(last) = works.last().map(|w| w.id) else {
                // The box sets its films named follow them.
                let written = &mut refreshed.box_sets;
                let read = crate::box_sets::fetch_box_sets(&self.catalog, provider, &stop, &self.announcer, written);
                match read.await {
                    Ok(stopped) => refreshed.stopped |= stopped,
                    Err(err) => tracing::warn!(%library, "box sets can't be read from the provider: {err}"),
                }
                return Ok(());
            };
            let mut answers = ask(provider, &works, &language).await;
            answers.sort_unstable_by_key(|(n, _)| *n);
            // What was found is written before a failure ends the run, and
            // the run goes on from just before the first that failed.
            let mut failed = None;
            for (n, answer) in answers {
                let Some(work) = works.get(n) else { continue };
                let movie = match answer {
                    Ok(Some(movie)) => movie,
                    // The provider doesn't know it now: it keeps what it
                    // has (catalog.md#refreshing).
                    Ok(None) => {
                        refreshed.kept += 1;
                        continue;
                    }
                    Err(ProviderError::Malformed(why)) => {
                        tracing::warn!(work = %work.id, "the provider's answer can't be read: {why}");
                        refreshed.kept += 1;
                        continue;
                    }
                    Err(err) => {
                        failed = failed.or(Some((n, err)));
                        continue;
                    }
                };
                let found = Metadata { language: Some(detail.language.clone()), ..crate::metadata(&movie, country) };
                match self.write(library, work, provider.provider(), &found).await? {
                    Written::Matched | Written::KeptApart => refreshed.refreshed += 1,
                    Written::Merged { .. } => refreshed.merged += 1,
                    Written::Stale => refreshed.stale += 1,
                }
            }
            if let Some((n, err)) = failed {
                if let Some(before) = n.checked_sub(1).and_then(|n| works.get(n)) {
                    refreshed.last = Some(before.id);
                }
                return Err(err.into());
            }
            refreshed.last = Some(last);
        }
    }
}

impl Refresher {
    /// Writes what the provider says of `work`, of `library`, now. A work
    /// that changed while it was asked (edited, or its credits written by
    /// matching) is written at its new revision, the answer being as new,
    /// if it's still one to refresh with the provider's id that was asked.
    async fn write(
        &self,
        library: Uuid,
        work: &MatchedWork,
        provider: &str,
        found: &Metadata,
    ) -> Result<Written, CatalogError> {
        let written = self.catalog.write_metadata(work.id, work.revision, provider, found, false).await?;
        if written != Written::Stale {
            return Ok(written);
        }
        let asked = |w: &MatchedWork| w.ids.iter().find(|(p, _)| p == provider).map(|(_, v)| v.clone());
        match self.catalog.matched_work(library, &work.kind, work.id).await? {
            Some(now) if asked(&now).is_some() && asked(&now) == asked(work) => {
                self.catalog.write_metadata(work.id, now.revision, provider, found, false).await
            }
            _ => Ok(Written::Stale),
        }
    }
}

/// What the provider says now of each of `works`, by its index.
async fn ask(
    provider: &dyn MetadataProvider,
    works: &[MatchedWork],
    language: &str,
) -> Vec<(usize, Result<Option<Movie>, ProviderError>)> {
    let own = provider.provider();
    // By index, not reference: a closure over a reference isn't general
    // enough for the job's `Send` future.
    stream::iter(0..works.len())
        .map(|n| async move {
            let id = works.get(n).and_then(|w| w.ids.iter().find(|(p, _)| p == own)).map(|(_, v)| v.as_str());
            match id {
                Some(id) => (n, provider.movie(id, language).await),
                None => (n, Ok(None)),
            }
        })
        .buffer_unordered(AT_ONCE)
        .collect()
        .await
}

/// Queues refreshing `library`'s matched works, as when its language or
/// country changes: one waiting for a provider runs again now, in case
/// there's one since.
pub async fn queue(jobs: &jobs::Jobs, library: Uuid) -> Result<(), db::DbError> {
    let subject = library.to_string();
    jobs.queue(REFRESH, &subject, Class::Upkeep, false).await?;
    jobs.hurry(REFRESH, Some(&subject)).await?;
    Ok(())
}

/// Hurries the refreshes waiting for a provider ([`NO_PROVIDER_WAIT`])
/// each time a TMDB connection comes online, from `changes` (the health
/// board's, taken before the saved connections open): one saved that
/// opens late (the server starting, or it couldn't open and the health
/// check tried it again) wakes them. Returns when `changes` closes.
pub async fn hurry_when_a_provider_opens(
    mut changes: tokio::sync::broadcast::Receiver<HealthChange>,
    connections: Connections,
    jobs: jobs::Jobs,
) {
    use tokio::sync::broadcast::error::RecvError;
    // Those open, as far as the changes said: a change between online and
    // degraded (a budget's "slow down") isn't one opening.
    let mut open = std::collections::HashSet::new();
    loop {
        let online = match changes.recv().await {
            Ok(HealthChange { connection, health: Some(Health::Online | Health::Degraded { .. }) }) => {
                if !open.insert(connection) {
                    continue;
                }
                match connections.store().get(connection).await {
                    Ok(Some(info)) => info.integration == "tmdb" && info.roles.contains(&Role::MetadataProvider),
                    Ok(None) => false,
                    // Unknown, it's taken as one: a hurry costs a look.
                    Err(err) => {
                        tracing::warn!(%connection, "the connection can't be read: {err}");
                        true
                    }
                }
            }
            Ok(HealthChange { connection, .. }) => {
                open.remove(&connection);
                false
            }
            // Changes missed: one may have opened, and which are open isn't
            // known.
            Err(RecvError::Lagged(_)) => {
                open.clear();
                true
            }
            Err(RecvError::Closed) => return,
        };
        if online && let Err(err) = jobs.hurry(REFRESH, None).await {
            tracing::warn!("refreshes waiting for a provider can't be hurried: {err}");
        }
    }
}

impl Handler for Refresher {
    fn kind(&self) -> &'static str {
        REFRESH
    }

    /// One run at a time, so a provider's budget goes to one library.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(REFRESH, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let Ok(library) = job.subject.parse::<Uuid>() else {
                return Err(JobError::give_up("the subject isn't a library's id"));
            };
            let mut refreshed = Refreshed::default();
            let result =
                self.refresh_library(library, job.checkpoint.as_deref(), || job.should_stop(), &mut refreshed).await;
            let titles = refreshed.refreshed + refreshed.merged;
            job.done(titles as u64);
            // Titles are said by their count, and box sets aren't titles.
            if titles == 0 && refreshed.box_sets > 0 {
                job.summary(crate::box_sets_summary(refreshed.box_sets));
            }
            if titles + refreshed.box_sets > 0 {
                tracing::info!(
                    %library,
                    refreshed = refreshed.refreshed,
                    merged = refreshed.merged,
                    kept = refreshed.kept,
                    stale = refreshed.stale,
                    "works were refreshed"
                );
                // A new best picture, or new people's photos, to fetch.
                if let Err(err) = job.queue(artwork::FETCH, "", Class::Upkeep).await {
                    tracing::warn!("fetching pictures can't be queued: {err}");
                }
            }
            if (result.is_err() || refreshed.stopped)
                && let Some(checkpoint) = refreshed.checkpoint()
            {
                job.checkpoint(&checkpoint).await?;
            }
            if let Err(err) = result {
                return Err(JobError::retry(err.to_string()));
            }
            if refreshed.stopped {
                return Ok(Done::Stopped);
            }
            if refreshed.no_provider {
                // The language changed all the same: once there's a
                // provider, the works follow it, going on from where a run
                // that stopped got to. Adding one wakes this, as does one
                // saved opening.
                job.waiting_for("provider");
                return Ok(Done::Held(NO_PROVIDER_WAIT));
            }
            Ok(Done::Finished)
        })
    }
}
