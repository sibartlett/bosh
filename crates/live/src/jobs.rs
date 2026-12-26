//! Live TV's jobs, all of the Live class: every 15 minutes, `live.due`
//! takes up new provider and guide connections and queues the refreshes
//! that are due: a provider's lineup on its schedule (`live.refresh`), and
//! each guide twice a day (`live.guide`), a provider's own right after its
//! lineup. One that failed is tried again later each time: after 15
//! minutes, then 30, an hour, and so on, up to [`AGAIN_AT_MOST`].

use std::sync::Arc;
use std::time::Duration;

use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule, Sources};
use uuid::Uuid;

use crate::{Live, LiveError};

pub const DUE: &str = "live.due";
pub const REFRESH: &str = "live.refresh";
pub const GUIDE: &str = "live.guide";
const DUE_EVERY: Duration = Duration::from_secs(15 * 60);
/// How often a guide is read again.
const GUIDE_EVERY: i64 = 12 * 3_600_000;
/// How long after a failed refresh the next is tried, the first time.
const AGAIN: i64 = 15 * 60_000;
/// The longest a failed refresh waits for the next.
pub(crate) const AGAIN_AT_MOST: i64 = 12 * 3_600_000;

/// How long to wait after `failures` failures in a row: `first`, doubled
/// for each failure after the first, and never more than `most`.
pub(crate) fn backoff(failures: i64, first: i64, most: i64) -> i64 {
    let doublings = u32::try_from(failures.saturating_sub(1).clamp(0, 32)).unwrap_or(32);
    first.saturating_mul(1_i64.checked_shl(doublings).unwrap_or(i64::MAX)).min(most)
}

/// Whether a refresh that failed `failures` times in a row, the last at
/// `failed`, may be tried again `now`.
fn again(failures: i64, failed: Option<i64>, now: i64) -> bool {
    failed.is_none_or(|failed| failed + backoff(failures, AGAIN, AGAIN_AT_MOST) <= now)
}

impl Live {
    /// The handlers of Live TV's jobs.
    pub fn handlers(&self) -> [Arc<dyn Handler>; 3] {
        [Arc::new(Due(self.clone())), Arc::new(Refresh(self.clone())), Arc::new(Guide(self.clone()))]
    }

    /// The schedule that finds what's due.
    pub fn schedule() -> Schedule {
        Schedule {
            name: DUE.into(),
            every: DUE_EVERY,
            kind: DUE,
            subject: String::new(),
            class: Class::Upkeep,
            check: true,
        }
    }

    /// The providers and guides whose refreshes are due now.
    pub async fn due(&self) -> Result<(Vec<Uuid>, Vec<Uuid>), LiveError> {
        self.adopt().await?;
        let now = self.now();
        let providers = sqlx::query!(
            r#"SELECT connection_id AS "id: Uuid", failures, failed FROM live_providers
               WHERE refreshed IS NULL OR refreshed + refresh_hours * 3600000 <= ?1 ORDER BY position"#,
            now
        )
        .fetch_all(self.0.db.read())
        .await?
        .into_iter()
        .filter(|p| again(p.failures, p.failed, now))
        .map(|p| p.id)
        .collect();
        let since = now - GUIDE_EVERY;
        let guides = sqlx::query!(
            r#"SELECT connection_id AS "id: Uuid", failures, failed FROM live_guides
               WHERE refreshed IS NULL OR refreshed <= ?1 ORDER BY position"#,
            since
        )
        .fetch_all(self.0.db.read())
        .await?
        .into_iter()
        .filter(|g| again(g.failures, g.failed, now))
        .map(|g| g.id)
        .collect();
        Ok((providers, guides))
    }

    /// When the next lineup or guide refresh is due, as [`Live::due`]
    /// finds it: on its schedule, but not before a failed one's wait is
    /// out. `None` with none to refresh.
    pub async fn next_refresh(&self) -> Result<Option<i64>, LiveError> {
        let providers = sqlx::query!(r#"SELECT refreshed, refresh_hours, failures, failed FROM live_providers"#)
            .fetch_all(self.0.db.read())
            .await?
            .into_iter()
            .map(|p| next_try(p.refreshed.map_or(0, |r| r + p.refresh_hours * 3_600_000), p.failures, p.failed));
        let guides = sqlx::query!(r#"SELECT refreshed, failures, failed FROM live_guides"#)
            .fetch_all(self.0.db.read())
            .await?
            .into_iter()
            .map(|g| next_try(g.refreshed.map_or(0, |r| r + GUIDE_EVERY), g.failures, g.failed));
        Ok(providers.chain(guides).min())
    }

    /// Every provider.
    async fn all_providers(&self) -> Result<Vec<Uuid>, LiveError> {
        Ok(sqlx::query_scalar!(r#"SELECT connection_id AS "id: Uuid" FROM live_providers ORDER BY position"#)
            .fetch_all(self.0.db.read())
            .await?)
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

/// When a refresh due at `due` is next tried: not before a failed one's
/// wait is out ([`again`]).
fn next_try(due: i64, failures: i64, failed: Option<i64>) -> i64 {
    match failed {
        Some(failed) if failures > 0 => due.max(failed + backoff(failures, AGAIN, AGAIN_AT_MOST)),
        _ => due,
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
            if providers.is_empty() && guides.is_empty() {
                job.nothing_to_do();
            } else {
                job.summary(due_summary(providers.len(), guides.len()));
            }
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

    /// The next lineup or guide refresh due, rather than the look every
    /// 15 minutes.
    fn next_time<'a>(&'a self, _now: i64) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async move { self.0.next_refresh().await.ok().flatten() })
    }
}

/// What a look found due: "1 lineup and 2 guides to refresh", leaving out
/// the one with none.
fn due_summary(lineups: usize, guides: usize) -> String {
    let some = |n: usize, one, many| (n > 0).then(|| jobs::counted(n as u64, one, many));
    let due = [some(lineups, "lineup", "lineups"), some(guides, "guide", "guides")];
    format!("{} to refresh", due.into_iter().flatten().collect::<Vec<_>>().join(" and "))
}

/// What the jobs that read `sources` read.
fn sources_of(sources: Result<Vec<Uuid>, LiveError>) -> Result<Option<Sources>, String> {
    let sources = sources.map_err(|err| err.to_string())?;
    Ok(Some(Sources::ByLastRun(sources.iter().map(Uuid::to_string).collect())))
}

struct Refresh(Live);

impl Handler for Refresh {
    fn kind(&self) -> &'static str {
        REFRESH
    }

    fn sources<'a>(&'a self) -> BoxFuture<'a, Result<Option<Sources>, String>> {
        Box::pin(async move { sources_of(self.0.all_providers().await) })
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let id = subject_id(&job)?;
            let first = match self.0.refresh(id).await {
                Ok(refreshed) => {
                    job.done(1);
                    refreshed.first
                }
                // Kept on the provider; the next due check tries again.
                Err(LiveError::Provider(key)) => {
                    tracing::info!(provider = %id, "a lineup couldn't be read: {key}");
                    job.failed_because(key);
                    job.summary("The lineup couldn't be read");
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

    fn sources<'a>(&'a self) -> BoxFuture<'a, Result<Option<Sources>, String>> {
        Box::pin(async move { sources_of(self.0.all_guides().await) })
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let id = subject_id(&job)?;
            match self.0.refresh_guide(id).await {
                Ok(_) => {
                    job.done(1);
                    Ok(Done::Finished)
                }
                Err(LiveError::NotFound(_)) => Ok(Done::Finished),
                Err(LiveError::Provider(key)) => {
                    tracing::info!(guide = %id, "a guide couldn't be read: {key}");
                    job.failed_because(key);
                    job.summary("The guide couldn't be read");
                    Ok(Done::Finished)
                }
                Err(err) => Err(JobError::retry(err.to_string())),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_due_is_counted_one_or_many() {
        assert_eq!(due_summary(1, 1), "1 lineup and 1 guide to refresh");
        assert_eq!(due_summary(0, 2), "2 guides to refresh");
        assert_eq!(due_summary(1, 0), "1 lineup to refresh");
    }

    #[test]
    fn a_failed_refresh_waits_longer_each_time() {
        let waits: Vec<i64> = (1..=8).map(|n| backoff(n, AGAIN, AGAIN_AT_MOST) / 60_000).collect();
        assert_eq!(waits, [15, 30, 60, 120, 240, 480, 720, 720]);
        assert_eq!(backoff(0, AGAIN, AGAIN_AT_MOST), AGAIN, "none yet waits the first");
        assert_eq!(backoff(i64::MAX, AGAIN, AGAIN_AT_MOST), AGAIN_AT_MOST, "never overflows");
        assert!(again(0, None, 0), "never failed");
        assert!(!again(3, Some(1_000), 1_000 + 59 * 60_000));
        assert!(again(3, Some(1_000), 1_000 + 60 * 60_000));
        assert_eq!(next_try(500, 0, None), 500);
        assert_eq!(next_try(0, 3, Some(1_000)), 1_000 + 60 * 60_000, "its wait, not now");
        assert_eq!(next_try(9_000_000_000, 1, Some(1_000)), 9_000_000_000, "its schedule, when later");
    }
}
