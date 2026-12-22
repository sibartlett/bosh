//! The server's own DNS check never opens or replaces a phone check.
use super::{Away, Lookup, StoreError};
use serde::{Deserialize, Serialize};
use std::sync::PoisonError;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Found,
    NotFound,
    Elsewhere,
    Timeout,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Daily {
    pub at: i64,
    pub result: Resolution,
    pub failed_since: Option<i64>,
    pub repeated: bool,
}

#[derive(Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Occasion {
    Invite = 1,
    Quick = 2,
    Phone = 4,
}

impl Away {
    /// Once per occasion, including across browsers. No administration
    /// privileges are granted by accepting the suggestion.
    pub async fn offer(&self, occasion: Occasion) -> Result<bool, StoreError> {
        let bit = occasion as i64;
        let mut tx = self.0.db.write().await?;
        let changed = sqlx::query!(
            "UPDATE away_address SET prompts = prompts | ?1 WHERE id = 1
             AND way IN ('home', 'home_https') AND (prompts & ?1) = 0",
            bit
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(changed == 1)
    }

    pub fn due(&self, changed: bool) -> Option<super::View> {
        let kept = self.0.kept.read().unwrap_or_else(PoisonError::into_inner);
        if kept.address.name.is_none()
            || !changed && kept.daily.as_ref().is_some_and(|last| self.now() - last.at < 86_400_000)
        {
            return None;
        }
        drop(kept);
        Some(self.view())
    }

    pub fn incident_since(&self) -> Option<i64> {
        let kept = self.0.kept.read().unwrap_or_else(PoisonError::into_inner);
        kept.daily.as_ref().filter(|d| d.repeated).and_then(|d| d.failed_since)
    }

    pub async fn checked(&self, before: &super::View, lookup: Lookup) -> Result<(), StoreError> {
        let now = self.now();
        self.change(|kept| {
            if kept.address != before.address || kept.set_at != before.set_at {
                return;
            }
            let result = match lookup {
                Lookup::Skipped => Resolution::Timeout,
                Lookup::NotFound => Resolution::NotFound,
                Lookup::Found(ips) if ips.is_empty() => Resolution::NotFound,
                Lookup::Found(ips) if kept.address.elsewhere(&ips, &kept.home_public) => Resolution::Elsewhere,
                Lookup::Found(_) => Resolution::Found,
            };
            let previous = kept.daily.as_ref().and_then(|d| d.failed_since);
            let failed = result != Resolution::Found;
            kept.daily = Some(Daily {
                at: now,
                result,
                failed_since: failed.then_some(previous.unwrap_or(now)),
                repeated: failed && previous.is_some(),
            });
        })
        .await?;
        Ok(())
    }
}
