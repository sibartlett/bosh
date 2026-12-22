//! Persistent per-story retries, independent of download reminders.
use crate::{
    PushError, Sent,
    inbox::Story,
    push::{RETRY_AFTER, TRIES},
};
use db::{Db, DbError};
use uuid::Uuid;

/// Persistent failure flags. Push occupies the original low bit.
pub const EXTERNAL_FAILURES: [(i64, &str); 3] = [(2, "email"), (4, "ntfy"), (8, "discord")];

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

    pub async fn finish(&self, db: &Db, now: i64, result: &Result<Sent, PushError>) -> Result<bool, DbError> {
        let id = self.story.id;
        let device = self.device;
        let mut tx = db.write().await?;
        let tries = self.tries + i64::from(matches!(result, Ok(Sent::Failed { .. })));
        let failed = matches!(result, Err(PushError::TooLong) | Ok(Sent::Gone)) || tries >= i64::from(TRIES);
        let remove = failed || matches!(result, Ok(Sent::Delivered) | Err(PushError::NotFound));
        if self.service != "push" {
            if remove {
                let deleted = sqlx::query!(
                    "DELETE FROM notification_outbox WHERE story=?1 AND service=?2 AND shared=?3",
                    id,
                    self.service,
                    self.shared
                )
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if deleted > 0 && (failed || matches!(result, Ok(Sent::Delivered))) {
                    if failed && !self.shared {
                        let bit =
                            EXTERNAL_FAILURES.iter().find(|(_, name)| *name == self.service).map_or(0, |(bit, _)| *bit);
                        sqlx::query!("UPDATE notifications SET failed=failed | ?2 WHERE id=?1", id, bit)
                            .execute(&mut *tx)
                            .await?;
                    }
                    if self.service != "email" {
                        let owner = (!self.shared).then_some(self.profile);
                        sqlx::query!(
                            "UPDATE notification_targets SET failed=?1 WHERE service=?2 AND profile IS ?3",
                            failed,
                            self.service,
                            owner
                        )
                        .execute(&mut *tx)
                        .await?;
                    }
                }
            } else {
                let due = now + RETRY_AFTER;
                sqlx::query!(
                    "UPDATE notification_outbox SET tries=?1,due=?2 WHERE story=?3 AND service=?4 AND shared=?5",
                    tries,
                    due,
                    id,
                    self.service,
                    self.shared
                )
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
            return Ok(failed);
        }
        if failed {
            sqlx::query!("UPDATE notifications SET failed=failed | 1 WHERE id=?1", id).execute(&mut *tx).await?;
        }
        if remove {
            sqlx::query!("DELETE FROM notification_push WHERE story=?1 AND device=?2", id, device)
                .execute(&mut *tx)
                .await?;
        } else {
            let due = now + RETRY_AFTER;
            sqlx::query!(
                "UPDATE notification_push SET tries=?3,due=?4 WHERE story=?1 AND device=?2",
                id,
                device,
                tries,
                due
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(failed)
    }
}
