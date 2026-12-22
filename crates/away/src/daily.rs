//! The server's own DNS check never opens or replaces a phone check.
use super::{Away, Lookup, StoreError};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How soon a name that failed is looked up again: its record may have
/// just been made, or the network was down for a moment.
const RETRY_MS: i64 = 15 * 60 * 1000;
/// The longest between two looks at a failing name: past it, the server
/// was off or asleep, or its clock was set.
const RUN_GAP_MS: i64 = 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Found,
    NotFound,
    // Found, but outside the home: a caution only, as a service in front of
    // the server may stand there.
    Elsewhere,
    Timeout,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Daily {
    pub at: i64,
    pub result: Resolution,
    // When its failures began, moved past any time the server was off.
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
    /// privileges are granted by accepting the suggestion. Not while the
    /// environment sets the address: Settings, where it leads, can't.
    pub async fn offer(&self, occasion: Occasion) -> Result<bool, StoreError> {
        if self.configured() || self.address().way.away() {
            return Ok(false);
        }
        let bit = occasion as i64;
        let mut tx = self.0.db.write().await?;
        let changed =
            sqlx::query!("UPDATE away_address SET prompts = prompts | ?1 WHERE id = 1 AND (prompts & ?1) = 0", bit)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        tx.commit().await?;
        Ok(changed == 1)
    }

    /// The address to look up now, if it's due: a day after it was found,
    /// sooner otherwise, or when the server's networks `changed`.
    pub fn due(&self, changed: bool) -> Option<super::View> {
        let view = self.view();
        if !view.address.looked_up() {
            return None;
        }
        let waits = view.daily.as_ref().is_some_and(|last| {
            let wait = if last.result == Resolution::Found { DAY_MS } else { RETRY_MS };
            // One in the future was before the clock was set back.
            (0..wait).contains(&(self.now() - last.at))
        });
        (changed || !waits).then_some(view)
    }

    /// Since when administrators should know the address fails: `Some(None)`
    /// when it doesn't. None while that isn't known (not looked up yet, or
    /// failing for less than a day), so an alert already open stands.
    pub fn incident(&self) -> Option<Option<i64>> {
        let view = self.view();
        if !view.address.looked_up() {
            return Some(None);
        }
        let daily = view.daily?;
        (daily.repeated || daily.failed_since.is_none()).then_some(daily.failed_since)
    }

    pub async fn checked(&self, before: &super::View, lookup: Lookup) -> Result<(), StoreError> {
        let now = self.now();
        self.change(|kept| {
            let address = self.in_use(kept).clone();
            if address != before.address || kept.set_at != before.set_at {
                return;
            }
            let result = match lookup {
                Lookup::Skipped => Resolution::Timeout,
                Lookup::NotFound => Resolution::NotFound,
                Lookup::Found(ips) if ips.is_empty() => Resolution::NotFound,
                Lookup::Found(ips) if address.elsewhere(&ips, &kept.home_public) => Resolution::Elsewhere,
                Lookup::Found(_) => Resolution::Found,
            };
            let failed = matches!(result, Resolution::NotFound | Resolution::Timeout);
            let failed_since = failed.then(|| {
                let Some((last, since)) = kept.daily.as_ref().and_then(|d| Some((d.at, d.failed_since?))) else {
                    return now;
                };
                // Only failing while the server ran counts towards the day.
                let gap = now - last;
                if (0..=RUN_GAP_MS).contains(&gap) { since } else { since + gap }
            });
            // A router restarting fails several in a minute: it takes a day of them.
            let repeated = failed_since.is_some_and(|at| now - at >= DAY_MS);
            kept.daily = Some(Daily { at: now, result, failed_since, repeated });
        })
        .await?;
        Ok(())
    }
}
