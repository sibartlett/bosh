//! Persistent per-story retries, independent of download reminders.
use crate::{
    PushError, Sent,
    inbox::Story,
    push::{RETRY_AFTER, TRIES},
};
use db::{Db, DbError};
use uuid::Uuid;

pub struct Delivery {
    pub story: Story,
    pub profile: Uuid,
    pub device: Uuid,
    pub urgent: bool,
    pub tries: i64,
    pub held: bool,
}

pub async fn due(db: &Db, now: i64) -> Result<Vec<Delivery>, DbError> {
    Ok(sqlx::query!(
        r#"SELECT n.id AS "id!",n.kind,n.subject AS "subject?: Uuid",n.detail,n.created,n.amount,
        n.urgent AS "urgent!: bool",p.profile AS "profile!: Uuid",p.device AS "device!: Uuid",p.tries,p.held AS "held!: bool"
        FROM notification_push p JOIN notifications n ON n.id=p.story
        WHERE p.due<=?1 ORDER BY p.profile,p.device,n.urgent DESC,n.id DESC"#,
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
            failed: false,
        },
        profile: r.profile,
        device: r.device,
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
            sqlx::query!("UPDATE notification_push SET held=1 WHERE story=?1 AND device=?2", id, device)
                .execute(&mut *tx)
                .await?;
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
        if failed {
            sqlx::query!("UPDATE notifications SET failed=1 WHERE id=?1", id).execute(&mut *tx).await?;
        }
        if failed || matches!(result, Ok(Sent::Delivered) | Err(PushError::NotFound)) {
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
