//! Moonbase settings belong to the profile that signed in. They have no
//! effect on Bosh playback or Jellyfin display preferences.

use serde::Serialize;
use uuid::Uuid;

use crate::{Accounts, AccountsError, TokenViewer};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Switches {
    #[serde(rename = "use24HourClock", skip_serializing_if = "Option::is_none")]
    pub clock: Option<bool>,
    #[serde(rename = "autoplayNextEpisode", skip_serializing_if = "Option::is_none")]
    pub autoplay: Option<bool>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Settings {
    pub global: Switches,
    pub desktop: Switches,
    pub mobile: Switches,
    pub tv: Switches,
}

pub struct Saved {
    pub settings: Settings,
    pub updated: i64,
}

pub enum Change {
    Created,
    Updated,
    Unchanged,
}

async fn read<'e>(db: impl sqlx::SqliteExecutor<'e>, profile: Uuid) -> Result<Option<Saved>, AccountsError> {
    let row = sqlx::query!(
        r#"SELECT updated, global_clock AS "gc: bool", global_autoplay AS "ga: bool",
                  desktop_clock AS "dc: bool", desktop_autoplay AS "da: bool",
                  mobile_clock AS "mc: bool", mobile_autoplay AS "ma: bool",
                  tv_clock AS "tc: bool", tv_autoplay AS "ta: bool"
           FROM moonbase_settings WHERE profile_id = ?1"#,
        profile
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| Saved {
        updated: row.updated,
        settings: Settings {
            global: Switches { clock: row.gc, autoplay: row.ga },
            desktop: Switches { clock: row.dc, autoplay: row.da },
            mobile: Switches { clock: row.mc, autoplay: row.ma },
            tv: Switches { clock: row.tc, autoplay: row.ta },
        },
    }))
}

impl Accounts {
    pub async fn moonbase_settings(&self, token: &TokenViewer) -> Result<Option<Saved>, AccountsError> {
        read(self.inner.db.read(), token.profile).await
    }

    /// Lock before reading so concurrent partial saves compose. Recheck the
    /// actual credential after the body arrives, even if a replacement
    /// token kept this sign-in's id.
    pub async fn edit_moonbase_settings(
        &self,
        token: &TokenViewer,
        presented: &str,
        edit: impl FnOnce(&mut Settings),
    ) -> Result<Change, AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let current = self.jellyfin_token_checked(presented).await?.ok_or(AccountsError::NotFound)?;
        if (current.id, current.profile) != (token.id, token.profile) {
            return Err(AccountsError::NotFound);
        }
        let old = read(&mut *tx, token.profile).await?;
        let before = old.as_ref().map(|v| v.settings).unwrap_or_default();
        let mut after = before;
        edit(&mut after);
        if before == after {
            return Ok(Change::Unchanged);
        }
        if after == Settings::default() {
            sqlx::query!("DELETE FROM moonbase_settings WHERE profile_id = ?1", token.profile)
                .execute(&mut *tx)
                .await?;
        } else {
            let now = self.now();
            sqlx::query!(
                "INSERT OR REPLACE INTO moonbase_settings
                 (profile_id, updated, global_clock, global_autoplay, desktop_clock, desktop_autoplay,
                  mobile_clock, mobile_autoplay, tv_clock, tv_autoplay)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                token.profile,
                now,
                after.global.clock,
                after.global.autoplay,
                after.desktop.clock,
                after.desktop.autoplay,
                after.mobile.clock,
                after.mobile.autoplay,
                after.tv.clock,
                after.tv.autoplay
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(if old.is_none() { Change::Created } else { Change::Updated })
    }
}
