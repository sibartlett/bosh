//! Clearing pictures nothing uses any more from the blob store
//! (ops.md#clean-up, catalog.md#artwork): a poster replaced, a photo of
//! someone no longer in the library, a picture added to choose from and
//! never chosen.
//!
//! The [`CLEAR_UP`] job looks at the whole store once a day. A picture
//! nothing in the catalog names is only noted, and goes once every look for
//! a week ([`catalog::PICTURES_WAIT_MS`]) has found the same and the catalog
//! still says so just before it goes ([`catalog::Catalog::pictures_due`]).
//! A look cut short, or one that couldn't read something, removes nothing.
//! One stored again meanwhile is left ([`Blobs::remove`]).

use std::collections::HashSet;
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
    /// Those removed.
    pub gone: usize,
    /// Asked to stop before the end: the rest wait for another run.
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
            // Left out of Coming up until the web client has a name for it.
            check: true,
        }
    }

    /// Forgets the covers no listing has named for a month, looks at every
    /// picture in the store, then removes those nothing has named for long
    /// enough, a few at a time, each asked about just before. `stop` is
    /// asked between; a look it or an error ends removes nothing.
    pub async fn run(&self, stop: impl Fn() -> bool) -> Result<Cleared, ClearUpError> {
        // Before the look, so their pictures start their wait at once.
        self.catalog.forget_unseen_covers().await?;
        let mut stored = HashSet::new();
        for first in 0..=u8::MAX {
            if stop() {
                return Ok(Cleared { stopped: true, ..Cleared::default() });
            }
            stored.extend(self.blobs.listed(first).await?);
        }
        let looked = stored.len();
        self.catalog.look_at_pictures(stored).await?;
        let mut gone = 0;
        while !stop() {
            let Some(due) = self.catalog.pictures_due().await? else {
                return Ok(Cleared { looked, gone, stopped: false });
            };
            for hash in &due {
                match self.blobs.remove(hash).await {
                    Ok(removed) => gone += usize::from(removed),
                    // Only tidying, left for another time.
                    Err(err) => tracing::warn!("a picture nothing uses can't be removed: {err}"),
                }
            }
            self.catalog.pictures_gone(&due).await?;
        }
        Ok(Cleared { looked, gone, stopped: true })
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
            let done = if cleared.stopped { Done::Stopped } else { Done::Finished };
            if cleared.gone == 0 {
                if !cleared.stopped {
                    job.nothing_to_do();
                }
                return Ok(done);
            }
            job.done(cleared.gone as u64);
            job.summary(match cleared.gone {
                1 => "Cleared 1 picture nothing used".to_owned(),
                n => format!("Cleared {n} pictures nothing used"),
            });
            tracing::info!(looked = cleared.looked, gone = cleared.gone, "pictures nothing used were cleared");
            Ok(done)
        })
    }
}
