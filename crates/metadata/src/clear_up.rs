//! Clearing pictures nothing uses any more from the blob store
//! (ops.md#clean-up, catalog.md#artwork): a poster replaced, a photo of
//! someone no longer in the library, a picture added to choose from and
//! never chosen.
//!
//! The [`CLEAR_UP`] job looks at the whole store once a day. A picture
//! nothing in the catalog names is only noted, and goes once every look for
//! a week ([`catalog::PICTURES_WAIT_MS`]) has found the same and the catalog
//! still says so as it's let go ([`catalog::Catalog::pictures_let_go`]).
//! A look cut short, or one that couldn't read something, removes nothing.
//! One stored again meanwhile is left ([`Blobs::remove`]).

use std::io;
use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, CatalogError};
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Schedule};

use crate::blobs::Blobs;

/// The job that clears pictures nothing uses; its subject is empty.
pub const CLEAR_UP: &str = "metadata.pictures_clear_up";
/// How often the store is looked at.
pub const CLEAR_UP_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// About how many pictures the catalog is asked of at a time: each asking
/// reads what every file's pictures were, so few askings, each of a size
/// that stays small in memory.
const ASKED_AT_ONCE: usize = 10_000;

#[derive(Debug, thiserror::Error)]
pub enum ClearUpError {
    #[error("the blob store can't be read: {0}")]
    Store(#[from] io::Error),
    #[error(transparent)]
    Catalog(#[from] CatalogError),
}

/// What a clear-up did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cleared {
    /// Pictures looked at.
    pub looked: usize,
    /// Those let go.
    pub gone: usize,
    /// Asked to stop before the end: nothing was let go.
    pub stopped: bool,
}

/// Clears pictures nothing uses from the blob store.
pub struct ClearUp {
    catalog: Catalog,
    blobs: Blobs,
}

impl ClearUp {
    pub fn new(catalog: Catalog, blobs: Blobs) -> Arc<Self> {
        Arc::new(Self { catalog, blobs })
    }

    /// Its schedule: once a day.
    pub fn schedule() -> Schedule {
        Schedule {
            name: CLEAR_UP.to_owned(),
            every: CLEAR_UP_EVERY,
            kind: CLEAR_UP,
            subject: String::new(),
            class: Class::Upkeep,
            check: true,
        }
    }

    /// Looks at every picture in the store, then lets go of those nothing
    /// has named for long enough. Any error, or `stop`, ends it before
    /// anything goes.
    pub async fn run(&self, stop: impl Fn() -> bool) -> Result<Cleared, ClearUpError> {
        let mut cleared = Cleared::default();
        let mut asked = Vec::new();
        for first in 0..=u8::MAX {
            if stop() {
                cleared.stopped = true;
                return Ok(cleared);
            }
            asked.extend(self.blobs.listed(first).await?);
            if asked.len() >= ASKED_AT_ONCE || first == u8::MAX {
                self.catalog.look_at_pictures(&asked).await?;
                cleared.looked += asked.len();
                asked.clear();
            }
        }
        let gone = self.catalog.pictures_let_go().await?;
        self.blobs.remove_all(&gone, "a picture nothing uses").await;
        cleared.gone = gone.len();
        Ok(cleared)
    }
}

impl Handler for ClearUp {
    fn kind(&self) -> &'static str {
        CLEAR_UP
    }

    /// One run at a time.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(CLEAR_UP, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let cleared = match ClearUp::run(self, || job.should_stop()).await {
                Ok(cleared) => cleared,
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            if cleared.stopped {
                return Ok(Done::Stopped);
            }
            if cleared.gone == 0 {
                job.nothing_to_do();
                return Ok(Done::Finished);
            }
            job.done(cleared.gone as u64);
            job.summary(match cleared.gone {
                1 => "Cleared 1 picture nothing used".to_owned(),
                n => format!("Cleared {n} pictures nothing used"),
            });
            tracing::info!(looked = cleared.looked, gone = cleared.gone, "pictures nothing used were cleared");
            Ok(Done::Finished)
        })
    }
}
