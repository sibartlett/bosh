//! The database's statistics, gathered as upkeep
//! ([ops.md](../../../specs/ops.md#the-databases-statistics)): SQLite plans
//! each query from what it knows of the tables, and on a large library a
//! plan made without knowing costs hundreds of milliseconds where the right
//! one costs a few.
//!
//! A [`STATISTICS`] job measures the tables that need it
//! ([`db::Db::gather_statistics`]): on its schedule, hourly, as a check
//! that's usually found nothing to do; and, queued by the parts that fill
//! the tables most, after a location's first scan and after a move in.

use std::sync::Arc;
use std::time::Duration;

use crate::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};

/// The job that gathers the database's statistics, for the whole server
/// (its subject is empty).
pub const STATISTICS: &str = "db.statistics";

/// How often its schedule looks: tables measured since are left alone, so
/// most runs only check.
pub const STATISTICS_EVERY: Duration = Duration::from_secs(60 * 60);

/// Its schedule.
pub fn schedule() -> Schedule {
    Schedule {
        name: STATISTICS.into(),
        every: STATISTICS_EVERY,
        kind: STATISTICS,
        subject: String::new(),
        class: Class::Upkeep,
        check: true,
    }
}

/// Its handler.
pub fn handler() -> Arc<dyn Handler> {
    Arc::new(Statistics)
}

struct Statistics;

impl Handler for Statistics {
    fn kind(&self) -> &'static str {
        STATISTICS
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let tables = job.db.gather_statistics().await.map_err(|err| JobError::retry(err.to_string()))?;
            if tables.is_empty() {
                job.nothing_to_do();
                return Ok(Done::Finished);
            }
            job.done(u64::try_from(tables.len()).unwrap_or(u64::MAX));
            let count = match tables.len() {
                1 => "1 table".to_owned(),
                n => format!("{n} tables"),
            };
            // Which they were is for the log.
            job.summary(format!("Updated the statistics of {count}"));
            tracing::info!(tables = tables.len(), names = tables.join(", "), "the database's statistics were gathered");
            Ok(Done::Finished)
        })
    }
}
