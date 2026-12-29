//! Moonbase settings belong to the profile that signed in. They have no
//! effect on Bosh playback or Jellyfin display preferences.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{Accounts, AccountsError, TokenViewer};

/// Only the fields projected by the Jellyfin adapter. Missing fields inherit.
pub type Layer = Map<String, Value>;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub global: Layer,
    pub desktop: Layer,
    pub mobile: Layer,
    pub tv: Layer,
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
    let row = sqlx::query!("SELECT updated, settings FROM moonbase_settings WHERE profile_id = ?1", profile)
        .fetch_optional(db)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let settings = serde_json::from_str(&row.settings).map_err(|err| sqlx::Error::Decode(Box::new(err)))?;
    Ok(Some(Saved { updated: row.updated, settings }))
}

/// Keep the writer through access checks, merge and validation of the result.
pub struct Edit<'a> {
    accounts: &'a Accounts,
    tx: sqlx::Transaction<'static, sqlx::Sqlite>,
    token: TokenViewer,
    presented: &'a str,
    old: Option<Saved>,
}

impl Accounts {
    pub async fn moonbase_settings(&self, token: &TokenViewer) -> Result<Option<Saved>, AccountsError> {
        read(self.inner.db.read(), token.profile).await
    }

    /// Recheck the actual credential, even if a replacement kept this sign-in's id.
    pub async fn moonbase_viewer(&self, token: &TokenViewer, presented: &str) -> Result<TokenViewer, AccountsError> {
        self.jellyfin_token_checked(presented)
            .await?
            .filter(|t| t.id == token.id && t.profile == token.profile)
            .ok_or(AccountsError::NotFound)
    }

    pub async fn edit_moonbase_settings<'a>(
        &'a self,
        token: &TokenViewer,
        presented: &'a str,
    ) -> Result<Edit<'a>, AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let token = self.moonbase_viewer(token, presented).await?;
        let old = read(&mut *tx, token.profile).await?;
        Ok(Edit { accounts: self, tx, token, presented, old })
    }
}

impl Edit<'_> {
    pub fn viewer(&self) -> &TokenViewer {
        &self.token
    }

    pub fn settings(&self) -> Settings {
        self.old.as_ref().map(|v| v.settings.clone()).unwrap_or_default()
    }

    pub async fn commit(mut self, after: Settings) -> Result<Change, AccountsError> {
        self.accounts.moonbase_viewer(&self.token, self.presented).await?;
        let empty = after == Settings::default();
        if self.old.as_ref().map_or(empty, |v| v.settings == after) {
            return Ok(Change::Unchanged);
        }
        let profile = self.token.profile;
        if empty {
            sqlx::query!("DELETE FROM moonbase_settings WHERE profile_id = ?1", profile).execute(&mut *self.tx).await?;
        } else {
            let now = self.accounts.now();
            let settings = serde_json::to_string(&after).map_err(|err| sqlx::Error::Encode(Box::new(err)))?;
            sqlx::query!(
                "INSERT INTO moonbase_settings (profile_id, updated, settings) VALUES (?1, ?2, ?3)
                 ON CONFLICT(profile_id) DO UPDATE SET updated = excluded.updated, settings = excluded.settings",
                profile,
                now,
                settings
            )
            .execute(&mut *self.tx)
            .await?;
        }
        self.tx.commit().await?;
        Ok(if self.old.is_none() { Change::Created } else { Change::Updated })
    }
}
