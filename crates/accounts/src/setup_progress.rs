//! How far setup's later steps got ([web.md](../../../specs/web.md#first-run-setup)):
//! kept on the server, so setup resumes from any browser, and the server
//! knows whether it finished.

use crate::{Accounts, AccountsError};

/// Setup's steps after the account, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupStep {
    Server,
    /// How to start: bring a Plex server over, or start fresh.
    Start,
    Libraries,
    /// Your Plex server, in Libraries' place when it's brought over.
    Plex,
    Playback,
}

impl SetupStep {
    pub const ALL: [Self; 5] = [Self::Server, Self::Start, Self::Libraries, Self::Plex, Self::Playback];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Start => "start",
            Self::Libraries => "libraries",
            Self::Plex => "plex",
            Self::Playback => "playback",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == text)
    }
}

/// Setup's progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupProgress {
    /// The step last open, where coming back resumes.
    pub at: SetupStep,
    pub done: Vec<SetupStep>,
    pub skipped: Vec<SetupStep>,
    pub finished: bool,
}

impl SetupProgress {
    /// Setup's later steps, from the start.
    pub fn fresh() -> Self {
        Self { at: SetupStep::Server, done: Vec::new(), skipped: Vec::new(), finished: false }
    }

    fn finished() -> Self {
        Self { finished: true, ..Self::fresh() }
    }
}

fn steps(json: &str) -> Vec<SetupStep> {
    let names: Vec<String> = serde_json::from_str(json).unwrap_or_default();
    let mut steps: Vec<SetupStep> = names.iter().filter_map(|n| SetupStep::parse(n)).collect();
    steps.dedup();
    steps
}

fn json(steps: &[SetupStep]) -> String {
    let mut names: Vec<&str> =
        SetupStep::ALL.into_iter().filter(|s| steps.contains(s)).map(SetupStep::as_str).collect();
    names.dedup();
    serde_json::to_string(&names).unwrap_or_else(|_| "[]".to_owned())
}

impl Accounts {
    /// Setup's progress; none while the server has no account. A server
    /// set up before progress was kept counts as finished.
    pub async fn setup_progress(&self) -> Result<Option<SetupProgress>, AccountsError> {
        let row =
            sqlx::query!(r#"SELECT at, done, skipped, finished AS "finished: bool" FROM setup_progress WHERE id = 1"#)
                .fetch_optional(self.inner.db.read())
                .await?;
        if let Some(row) = row {
            return Ok(Some(SetupProgress {
                at: SetupStep::parse(&row.at).unwrap_or(SetupStep::Server),
                done: steps(&row.done),
                skipped: steps(&row.skipped),
                finished: row.finished,
            }));
        }
        Ok((!self.setup_needed().await?).then(SetupProgress::finished))
    }

    /// Keeps setup's progress. A step is done or skipped, never both: done
    /// wins. Setup once finished stays finished, whatever a page that
    /// didn't know says.
    pub async fn set_setup_progress(&self, progress: &SetupProgress) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let any =
            sqlx::query_scalar!("SELECT EXISTS (SELECT 1 FROM accounts) AS \"any: bool\"").fetch_one(&mut *tx).await?;
        if !any {
            return Err(AccountsError::NotFound);
        }
        Self::write_setup_progress(&mut tx, progress).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn write_setup_progress(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        progress: &SetupProgress,
    ) -> Result<(), AccountsError> {
        let skipped: Vec<SetupStep> = progress.skipped.iter().copied().filter(|s| !progress.done.contains(s)).collect();
        let (at, done, skipped) = (progress.at.as_str(), json(&progress.done), json(&skipped));
        sqlx::query!(
            "INSERT INTO setup_progress (id, at, done, skipped, finished) VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET at = excluded.at, done = excluded.done, skipped = excluded.skipped,
                 finished = setup_progress.finished OR excluded.finished",
            at,
            done,
            skipped,
            progress.finished
        )
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_kept_in_order_once_each() {
        let kept = json(&[SetupStep::Playback, SetupStep::Server, SetupStep::Playback]);
        assert_eq!(kept, r#"["server","playback"]"#);
        assert_eq!(steps(&kept), vec![SetupStep::Server, SetupStep::Playback]);
        assert_eq!(steps(r#"["server","nowhere",3]"#), Vec::<SetupStep>::new(), "what isn't a list of names is none");
        assert_eq!(steps(r#"["libraries","nowhere"]"#), vec![SetupStep::Libraries]);
    }
}
