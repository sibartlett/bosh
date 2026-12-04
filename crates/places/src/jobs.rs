//! Places' job ([overview.md](../../../specs/overview.md#work-and-the-scheduler)):
//! the hourly look at whether DB-IP's list is due, and Try now. It runs
//! as Activity → Tasks shows the other periodic work.

use std::sync::Arc;
use std::time::Duration;

use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};

use crate::{Places, Updated};

/// Downloads DB-IP's country list when it's due.
pub const UPDATE: &str = "places.update";
/// How often it looks: a download waits for its next try, or the new
/// month's list, which is looked for once a day.
pub const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

/// The look, every hour, the first a minute after start.
pub fn schedule() -> Schedule {
    Schedule {
        name: UPDATE.into(),
        every: CHECK_EVERY,
        kind: UPDATE,
        subject: String::new(),
        class: Class::Live,
        check: true,
    }
}

pub fn handler(places: &Places) -> Arc<dyn Handler> {
    Arc::new(Update(places.clone()))
}

struct Update(Places);

impl Handler for Update {
    fn kind(&self) -> &'static str {
        UPDATE
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            match self.0.update().await {
                Updated::Nothing | Updated::NotYet(_) => job.nothing_to_do(),
                Updated::Downloaded(month) => {
                    job.done(1);
                    job.summary(format!("Downloaded DB-IP's country list for {month}"));
                }
                Updated::Failed(why) => {
                    // Recorded and shown; its next try is the list's own.
                    job.failed(1);
                    job.summary(format!("Couldn't download the country list: {why}"));
                }
            }
            Ok(Done::Finished)
        })
    }
}
