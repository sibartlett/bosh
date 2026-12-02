//! Backups' jobs ([overview.md](../../../specs/overview.md#work-and-the-scheduler)):
//! the hourly look at whether the daily backup is due, and Back up now.

use std::sync::Arc;

use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};

use crate::{Backups, DAILY_CHECK_EVERY, Kind};

/// Makes the daily backup when it's due.
pub const DAILY: &str = "backups.daily";
/// Makes a backup someone asked for.
pub const NOW: &str = "backups.now";

/// The daily backup's look, every hour, the first a minute after start: a
/// backup missed while the server was off is made then.
pub fn schedule() -> Schedule {
    Schedule {
        name: DAILY.into(),
        every: DAILY_CHECK_EVERY,
        kind: DAILY,
        subject: String::new(),
        class: Class::Live,
        check: true,
    }
}

/// The handlers for both jobs.
pub fn handlers(backups: &Backups) -> [Arc<dyn Handler>; 2] {
    [Arc::new(Daily(backups.clone())), Arc::new(Now(backups.clone()))]
}

struct Daily(Backups);

impl Handler for Daily {
    fn kind(&self) -> &'static str {
        DAILY
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let due = self.0.daily_due().await.map_err(|err| JobError::retry(err.to_string()))?;
            if due {
                // A failure is recorded and shown; the next hour tries again.
                report(&job, self.0.back_up(Kind::Daily).await);
            } else {
                job.nothing_to_do();
            }
            Ok(Done::Finished)
        })
    }

    /// The daily backup's time, rather than the hourly look; now, while
    /// one is due (missed while the server was off, or failed), as the
    /// next look makes it.
    fn next_time<'a>(&'a self, now: i64) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async move {
            if self.0.daily_due().await.unwrap_or(false) {
                return Some(now);
            }
            self.0.next_daily_at(now).await.ok()
        })
    }
}

/// A backup's run, for its record: made, with its file's name, or why not.
fn report(job: &JobCx, made: Result<std::path::PathBuf, crate::BackupError>) {
    match made {
        Ok(path) => {
            job.done(1);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            job.summary(format!("Made {name}"));
        }
        Err(err) => {
            job.failed(1);
            job.summary(format!("The backup failed: {err}"));
        }
    }
}

struct Now(Backups);

impl Handler for Now {
    fn kind(&self) -> &'static str {
        NOW
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            // Recorded and shown either way; asked again, it's asked again.
            report(&job, self.0.back_up(Kind::Manual).await);
            Ok(Done::Finished)
        })
    }
}
