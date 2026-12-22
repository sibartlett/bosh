//! Persistent per-story retries, independent of download reminders.
use crate::{
    PushError, Sent,
    inbox::Story,
    push::{RETRY_AFTER, TRIES},
};
use db::{Db, DbError};
use std::time::Duration;
use uuid::Uuid;

/// Persistent failure flags. Push occupies the original low bit.
pub const EXTERNAL_FAILURES: [(i64, &str); 3] = [(2, "email"), (4, "ntfy"), (8, "discord")];

/// How a delivery went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    /// It didn't go. Tried again [`RETRY_AFTER`] later, [`TRIES`] times in all.
    Failed,
    /// It didn't go, or may have, and trying again won't help or could send
    /// it twice.
    GivenUp,
    /// It has nowhere to go any more, or no one it's for.
    Dropped,
    /// Never sent: a limit has no room for it yet. Spends no try.
    Later(Duration),
}

impl From<Result<Sent, PushError>> for Outcome {
    fn from(result: Result<Sent, PushError>) -> Self {
        match result {
            Ok(Sent::Delivered) => Self::Delivered,
            Ok(Sent::Failed { .. }) => Self::Failed,
            Ok(Sent::Gone) | Err(PushError::TooLong) => Self::GivenUp,
            Err(PushError::NotFound) => Self::Dropped,
            Ok(Sent::NotYet) | Err(_) => Self::Later(Duration::from_millis(RETRY_AFTER.unsigned_abs())),
        }
    }
}

pub struct Delivery {
    pub story: Story,
    pub profile: Uuid,
    pub device: Uuid,
    pub service: String,
    pub shared: bool,
    pub urgent: bool,
    pub tries: i64,
    pub held: bool,
}

pub async fn due(db: &Db, now: i64) -> Result<Vec<Delivery>, DbError> {
    Ok(sqlx::query!(
        r#"SELECT n.id AS "id!",n.kind,n.subject AS "subject?: Uuid",n.detail,n.created,n.amount,
        n.urgent AS "urgent!: bool",p.profile AS "profile!: Uuid",p.device AS "device!: Uuid",'push' AS "service!: String",0 AS "shared!: bool",p.tries,p.held AS "held!: bool"
        FROM notification_push p JOIN notifications n ON n.id=p.story
        WHERE p.due<=?1
        UNION ALL SELECT n.id,n.kind,n.subject,n.detail,n.created,n.amount,n.urgent,n.profile,zeroblob(16),o.service,o.shared,o.tries,o.held
        FROM notification_outbox o JOIN notifications n ON n.id=o.story WHERE o.due<=?1 ORDER BY 1 DESC"#,
        now
    )
    .fetch_all(db.read())
    .await?
    .into_iter()
    .map(|r| Delivery {
        story: Story {
            id: r.id,
            kind: r.kind,
            subject: r.subject,
            detail: r.detail,
            created: r.created,
            amount: r.amount,
            seen: false,
            failed: 0,
        },
        profile: r.profile,
        device: r.device,
        service: r.service,
        shared: r.shared,
        urgent: r.urgent,
        tries: r.tries,
        held: r.held,
    })
    .collect())
}

impl Delivery {
    pub async fn hold(&self, db: &Db) -> Result<(), DbError> {
        if !self.held {
            let id = self.story.id;
            let device = self.device;
            let mut tx = db.write().await?;
            if self.service != "push" {
                sqlx::query!(
                    "UPDATE notification_outbox SET held=1 WHERE story=?1 AND service=?2 AND shared=?3",
                    id,
                    self.service,
                    self.shared
                )
                .execute(&mut *tx)
                .await?;
            } else {
                sqlx::query!("UPDATE notification_push SET held=1 WHERE story=?1 AND device=?2", id, device)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
        }
        Ok(())
    }

    /// Records how it went. True once it's given up.
    pub async fn finish(&self, db: &Db, now: i64, outcome: Outcome) -> Result<bool, DbError> {
        let id = self.story.id;
        let device = self.device;
        let push = self.service == "push";
        let mut tx = db.write().await?;
        // Replacing the destination since this was read starts it afresh.
        let before = if push {
            self.tries
        } else {
            sqlx::query_scalar!(
                "SELECT tries FROM notification_outbox WHERE story=?1 AND service=?2 AND shared=?3",
                id,
                self.service,
                self.shared
            )
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(self.tries)
        };
        let tries = before + i64::from(outcome == Outcome::Failed);
        let failed = outcome == Outcome::GivenUp || tries >= i64::from(TRIES);
        if failed || matches!(outcome, Outcome::Delivered | Outcome::Dropped) {
            let removed = if push {
                sqlx::query!("DELETE FROM notification_push WHERE story=?1 AND device=?2", id, device)
                    .execute(&mut *tx)
                    .await?
            } else {
                sqlx::query!(
                    "DELETE FROM notification_outbox WHERE story=?1 AND service=?2 AND shared=?3",
                    id,
                    self.service,
                    self.shared
                )
                .execute(&mut *tx)
                .await?
            };
            // A subscription that's gone took its pushes with it. Any other
            // delivery already gone was cancelled while it was sent.
            let ours = push || removed.rows_affected() > 0;
            if ours && failed && !self.shared {
                let bit = if push {
                    1
                } else {
                    EXTERNAL_FAILURES.iter().find(|(_, name)| *name == self.service).map_or(0, |(bit, _)| *bit)
                };
                // Each channel's daily summary is a story of its own. People
                // see the one in Bosh.
                sqlx::query!(
                    "UPDATE notifications SET failed=failed | ?2 WHERE id=?1 OR (channel='bosh' AND
                     (profile,kind,created)=(SELECT profile,kind,created FROM notifications WHERE id=?1 AND channel IS NOT NULL))",
                    id,
                    bit
                )
                .execute(&mut *tx)
                .await?;
            }
            if ours && !matches!(self.service.as_str(), "push" | "email") && outcome != Outcome::Dropped {
                let owner = (!self.shared).then_some(self.profile);
                crate::routes::mark(&mut tx, &self.service, owner, failed).await?;
            }
        } else {
            let after = if let Outcome::Later(wait) = outcome {
                i64::try_from(wait.as_millis()).unwrap_or(RETRY_AFTER).max(1)
            } else {
                RETRY_AFTER
            };
            let due = now.saturating_add(after);
            if push {
                sqlx::query!(
                    "UPDATE notification_push SET tries=?3,due=?4 WHERE story=?1 AND device=?2",
                    id,
                    device,
                    tries,
                    due
                )
                .execute(&mut *tx)
                .await?;
            } else {
                // Held, those a limit keeps back go as one.
                let held = self.held || matches!(outcome, Outcome::Later(_));
                sqlx::query!(
                    "UPDATE notification_outbox SET tries=?1,due=?2,held=?6 WHERE story=?3 AND service=?4 AND shared=?5",
                    tries,
                    due,
                    id,
                    self.service,
                    self.shared,
                    held
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(failed)
    }
}
