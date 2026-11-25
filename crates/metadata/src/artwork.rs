//! Fetching artwork (catalog.md#artwork): the [`FETCH`] job downloads each
//! work's chosen picture of each kind into the [`Blobs`] store. So far the
//! chosen one is always the provider's, as nothing else gives pictures yet.
//!
//! Pictures come from where the provider said, which is untrusted: each is
//! fetched through an [`OutsideClient`] that reaches only the public
//! internet (redirects too), in bounded time and size, and is kept only if
//! its own bytes say it's a JPEG, PNG, WebP or GIF ([`picture`]). One that
//! can't be fetched is tried again later, waiting longer each time, or a
//! week when trying soon won't help, as the catalog keeps
//! ([`Catalog::fetch_later`]).
//!
//! The job is queued after a run of matching that matched something, and
//! on a schedule; it finds its own work in the catalog. Pictures are kept
//! as the provider gives them: resizing to the widths clients ask for
//! comes later.

use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, CatalogError, ToFetch};
use context::Context;
use futures_util::{StreamExt, stream};
use integrations::{Budget, Call, Limits, OutsideClient, OutsideError, Reach, Redactor, StatusCode};
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Schedule};

use crate::blobs::Blobs;
use crate::picture;

/// The job that fetches chosen pictures; its subject is empty.
pub const FETCH: &str = "metadata.artwork";
/// How often the catalog is looked at for pictures to fetch.
pub const FETCH_EVERY: Duration = Duration::from_secs(5 * 60);
/// The largest picture kept.
pub const PICTURE_AT_MOST: usize = 20 * 1024 * 1024;
/// How long one picture may take to fetch.
pub const PICTURE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long one may wait for the budget and then fetch: a server that
/// asked to slow down holds up no run longer than this.
const PICTURE_WAITS_AT_MOST: Duration = Duration::from_secs(2 * 60);
/// Pictures read from the catalog at a time.
const PAGE: u32 = 32;
/// Pictures fetched at once.
const AT_ONCE: usize = 4;

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fetched {
    /// Pictures now in the blob store.
    pub fetched: usize,
    /// Pictures that couldn't be: tried again later.
    pub failed: usize,
    /// Pictures that changed while they were fetched: left for later.
    pub stale: usize,
    /// It stopped early, as asked.
    pub stopped: bool,
}

/// Why a picture couldn't be fetched.
struct Failure {
    why: String,
    /// Trying again soon won't help.
    for_good: bool,
}

impl Failure {
    fn now(why: impl Into<String>) -> Self {
        Self { why: why.into(), for_good: false }
    }

    fn for_good(why: impl Into<String>) -> Self {
        Self { why: why.into(), for_good: true }
    }
}

/// What became of one picture: kept, or why not.
type Outcome = Result<Kept, Failure>;

/// A picture fetched and kept.
struct Kept {
    hash: String,
    width: u32,
    height: u32,
}

/// Fetches pictures, and runs [`FETCH`] jobs.
pub struct Fetcher {
    catalog: Catalog,
    blobs: Blobs,
    http: OutsideClient,
}

/// A client for pictures: the public internet only, with a budget of its
/// own.
pub fn picture_client(context: Context) -> Result<OutsideClient, OutsideError> {
    let budget = Budget::new(context.clone(), Limits::default());
    OutsideClient::new(context, Reach::Public, budget, Redactor::default())
}

impl Fetcher {
    pub fn new(catalog: Catalog, blobs: Blobs, http: OutsideClient) -> Arc<Self> {
        Arc::new(Self { catalog, blobs, http })
    }

    /// The schedule that looks for pictures to fetch.
    pub fn schedule() -> Schedule {
        Schedule {
            name: FETCH.to_owned(),
            every: FETCH_EVERY,
            kind: FETCH,
            subject: String::new(),
            class: Class::Upkeep,
        }
    }

    /// Fetches every chosen picture not fetched yet.
    pub async fn fetch_all(&self, stop: impl Fn() -> bool) -> Result<Fetched, CatalogError> {
        let mut fetched = Fetched::default();
        let mut after = None;
        loop {
            if stop() {
                fetched.stopped = true;
                return Ok(fetched);
            }
            let page = self.catalog.artwork_to_fetch(after, PAGE).await?;
            let Some(last) = page.last() else {
                return Ok(fetched);
            };
            after = Some(last.id);
            // By index, not reference: a closure over a reference isn't
            // general enough for the job's `Send` future.
            let page = &page;
            let outcomes: Vec<(usize, Outcome)> = stream::iter(0..page.len())
                .map(|n| async move {
                    match page.get(n) {
                        Some(picture) => (n, self.fetch(&picture.url).await),
                        None => (n, Err(Failure::now("gone"))),
                    }
                })
                .buffer_unordered(AT_ONCE)
                .collect()
                .await;
            for (n, outcome) in outcomes {
                let Some(picture) = page.get(n) else { continue };
                self.write(picture, outcome, &mut fetched).await?;
            }
        }
    }

    /// Fetches the picture at `url` into the blob store.
    async fn fetch(&self, url: &str) -> Outcome {
        let Ok(url) = url::Url::parse(url) else {
            return Err(Failure::for_good("its address can't be read"));
        };
        let call = Call::get(url).timeout(PICTURE_TIMEOUT).at_most(PICTURE_AT_MOST);
        let answer = match tokio::time::timeout(PICTURE_WAITS_AT_MOST, self.http.send(call)).await {
            Err(_) => return Err(Failure::now("its server asked to wait")),
            Ok(Ok(answer)) => answer,
            // An address that isn't public may be a name the local network
            // answers for while the internet is down: tried again, as a
            // redirect loop is, waiting longer each time.
            Ok(Err(
                err @ (OutsideError::TimedOut { .. }
                | OutsideError::Failed { .. }
                | OutsideError::Forbidden { .. }
                | OutsideError::TooManyRedirects { .. }),
            )) => return Err(Failure::now(err.to_string())),
            Ok(Err(err)) => return Err(Failure::for_good(err.to_string())),
        };
        let status = answer.status;
        if !status.is_success() {
            let why = format!("the server answered {}", status.as_u16());
            let soon = status.is_server_error()
                || status == StatusCode::TOO_MANY_REQUESTS
                || status == StatusCode::REQUEST_TIMEOUT;
            return Err(if soon { Failure::now(why) } else { Failure::for_good(why) });
        }
        let Some((_, width, height)) = picture::read(&answer.body) else {
            return Err(Failure::for_good("it isn't a JPEG, PNG, WebP or GIF that can be read"));
        };
        // A blob that can't be written may be one folder's trouble: this
        // picture waits, and the rest go on.
        match self.blobs.put(answer.body).await {
            Ok(hash) => Ok(Kept { hash, width, height }),
            Err(err) => {
                tracing::warn!("a picture can't be written to the blob store: {err}");
                Err(Failure::now(format!("the blob store can't be written: {err}")))
            }
        }
    }

    async fn write(&self, picture: &ToFetch, outcome: Outcome, fetched: &mut Fetched) -> Result<(), CatalogError> {
        match outcome {
            Ok(kept) => {
                if self.catalog.artwork_fetched(picture, &kept.hash, Some(kept.width), Some(kept.height)).await? {
                    fetched.fetched += 1;
                } else {
                    fetched.stale += 1;
                }
            }
            Err(failure) => {
                tracing::debug!(work = %picture.work, kind = picture.kind, "a picture can't be fetched: {}", failure.why);
                if self.catalog.fetch_later(picture, &failure.why, failure.for_good).await? > 0 {
                    fetched.failed += 1;
                } else {
                    fetched.stale += 1;
                }
            }
        }
        Ok(())
    }
}

/// Queues fetching pictures: after matching found works.
pub async fn queue(jobs: &jobs::Jobs, class: Class) -> Result<(), db::DbError> {
    jobs.queue(FETCH, "", class, class == Class::Waiting).await
}

impl Handler for Fetcher {
    fn kind(&self) -> &'static str {
        FETCH
    }

    /// One run at a time, so two never fetch the same pictures.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(FETCH, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let fetched = match self.fetch_all(|| job.should_stop()).await {
                Ok(fetched) => fetched,
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            if fetched.fetched + fetched.failed > 0 {
                tracing::info!(
                    fetched = fetched.fetched,
                    failed = fetched.failed,
                    stale = fetched.stale,
                    "pictures were fetched"
                );
            }
            if fetched.stopped {
                // Nothing to go on from: what was fetched is out of the
                // way of the next run.
                job.checkpoint(b"").await?;
                return Ok(Done::Stopped);
            }
            Ok(Done::Finished)
        })
    }
}
