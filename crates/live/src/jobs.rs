//! Live TV's jobs, all of the Live class: every 15 minutes, `live.due`
//! takes up new provider and guide connections and queues the refreshes
//! that are due: a provider's lineup on its schedule (`live.refresh`), and
//! each guide twice a day (`live.guide`), a provider's own right after its
//! lineup.

use std::sync::Arc;
use std::time::Duration;

use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use crate::{Live, LiveError};

pub const DUE: &str = "live.due";
pub const REFRESH: &str = "live.refresh";
pub const GUIDE: &str = "live.guide";
const DUE_EVERY: Duration = Duration::from_secs(15 * 60);
/// How often a guide is read again.
const GUIDE_EVERY: i64 = 12 * 3_600_000;

impl Live {
    /// The handlers of Live TV's jobs.
    pub fn handlers(&self) -> [Arc<dyn Handler>; 3] {
        [Arc::new(Due(self.clone())), Arc::new(Refresh(self.clone())), Arc::new(Guide(self.clone()))]
    }

    /// The schedule that finds what's due.
    pub fn schedule() -> Schedule {
        Schedule { name: DUE.into(), every: DUE_EVERY, kind: DUE, subject: String::new(), class: Class::Upkeep }
    }

    /// The providers and guides whose refreshes are due now.
    pub async fn due(&self) -> Result<(Vec<Uuid>, Vec<Uuid>), LiveError> {
        self.adopt().await?;
        let now = self.now();
        let providers = sqlx::query_scalar!(
            r#"SELECT connection_id AS "id: Uuid" FROM live_providers
               WHERE refreshed IS NULL OR refreshed + refresh_hours * 3600000 <= ?1 ORDER BY position"#,
            now
        )
        .fetch_all(self.0.db.read())
        .await?;
        let since = now - GUIDE_EVERY;
        let guides = sqlx::query_scalar!(
            r#"SELECT connection_id AS "id: Uuid" FROM live_guides
               WHERE refreshed IS NULL OR refreshed <= ?1 ORDER BY position"#,
            since
        )
        .fetch_all(self.0.db.read())
        .await?;
        Ok((providers, guides))
    }

    /// Every guide.
    pub async fn all_guides(&self) -> Result<Vec<Uuid>, LiveError> {
        Ok(sqlx::query_scalar!(r#"SELECT connection_id AS "id: Uuid" FROM live_guides ORDER BY position"#)
            .fetch_all(self.0.db.read())
            .await?)
    }

    /// A provider's guides: its own, and the one its playlist names.
    async fn guides_of(&self, provider: Uuid) -> Result<Vec<Uuid>, LiveError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT g.connection_id AS "id: Uuid" FROM live_guides g JOIN live_providers p
                   ON p.connection_id = ?1 AND (g.connection_id = p.connection_id OR g.connection_id = p.header_guide)"#,
            provider
        )
        .fetch_all(self.0.db.read())
        .await?)
    }
}

fn subject_id(job: &JobCx) -> Result<Uuid, JobError> {
    Uuid::parse_str(&job.subject).map_err(|_| JobError::give_up("not a connection's id"))
}

struct Due(Live);

impl Handler for Due {
    fn kind(&self) -> &'static str {
        DUE
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let (providers, guides) = self.0.due().await.map_err(|err| JobError::retry(err.to_string()))?;
            for id in providers {
                job.queue(REFRESH, &id.to_string(), Class::Live)
                    .await
                    .map_err(|err| JobError::retry(err.to_string()))?;
            }
            for id in guides {
                job.queue(GUIDE, &id.to_string(), Class::Live).await.map_err(|err| JobError::retry(err.to_string()))?;
            }
            Ok(Done::Finished)
        })
    }
}

struct Refresh(Live);

impl Handler for Refresh {
    fn kind(&self) -> &'static str {
        REFRESH
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let id = subject_id(&job)?;
            let first = match self.0.refresh(id).await {
                Ok(refreshed) => refreshed.first,
                // Kept on the provider; the next due check tries again.
                Err(LiveError::Provider(key)) => {
                    tracing::info!(provider = %id, "a lineup couldn't be read: {key}");
                    return Ok(Done::Finished);
                }
                Err(LiveError::NotFound(_)) => return Ok(Done::Finished),
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            // A new lineup's channels may be in any guide; otherwise its own
            // guides are read again after it.
            let guides = if first { self.0.all_guides().await } else { self.0.guides_of(id).await }
                .map_err(|err| JobError::retry(err.to_string()))?;
            for guide in guides {
                job.queue(GUIDE, &guide.to_string(), Class::Live)
                    .await
                    .map_err(|err| JobError::retry(err.to_string()))?;
            }
            Ok(Done::Finished)
        })
    }
}

struct Guide(Live);

impl Handler for Guide {
    fn kind(&self) -> &'static str {
        GUIDE
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let id = subject_id(&job)?;
            match self.0.refresh_guide(id).await {
                Ok(_) | Err(LiveError::NotFound(_)) => Ok(Done::Finished),
                Err(LiveError::Provider(key)) => {
                    tracing::info!(guide = %id, "a guide couldn't be read: {key}");
                    Ok(Done::Finished)
                }
                Err(err) => Err(JobError::retry(err.to_string())),
            }
        })
    }
}
