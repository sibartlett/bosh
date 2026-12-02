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

    fn run<'a>(&'a self, _job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let due = self.0.daily_due().await.map_err(|err| JobError::retry(err.to_string()))?;
            if due {
                // A failure is recorded and shown; the next hour tries again.
                let _ = self.0.back_up(Kind::Daily).await;
            }
            Ok(Done::Finished)
        })
    }
}

struct Now(Backups);

impl Handler for Now {
    fn kind(&self) -> &'static str {
        NOW
    }

    fn run<'a>(&'a self, _job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            // Recorded and shown either way; asked again, it's asked again.
            let _ = self.0.back_up(Kind::Manual).await;
            Ok(Done::Finished)
        })
    }
}
