//! The provider the server's environment sets
//! ([accounts.md](../../../../specs/accounts.md#from-the-environment)):
//! used instead of the one Settings saved, which is kept as it was. Its row
//! holds its links and the owner's sign-in choices; its client secret stays
//! in memory alone.

use uuid::Uuid;
use zeroize::Zeroizing;

use super::flows::lock;
use super::providers::ProviderRow;
use super::{KindError, ProviderState, audit};
use crate::{Accounts, AccountsError, SessionViewer};

/// A provider set outside Settings.
#[derive(Clone)]
pub struct ConfiguredProvider {
    pub kind: &'static str,
    /// Its name, for its button.
    pub name: String,
    pub settings: serde_json::Value,
    pub secret: Zeroizing<String>,
}

impl std::fmt::Debug for ConfiguredProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfiguredProvider")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

/// The configured provider, and the row its links are kept with.
#[derive(Clone)]
pub(super) struct InUse {
    row: Uuid,
    provider: ConfiguredProvider,
}

impl InUse {
    /// Puts what the environment sets over what its row holds, and
    /// `address`, Bosh's own, over the address saved with it.
    pub(super) fn over(&self, row: &mut ProviderRow, address: Option<&String>) {
        if row.id != self.row {
            return;
        }
        row.configured = Some(self.provider.secret.clone());
        row.name.clone_from(&self.provider.name);
        row.settings.clone_from(&self.provider.settings);
        if let Some(address) = address {
            row.address.clone_from(address);
        }
    }
}

/// A provider's name as it's kept; none when it can't be one.
pub fn provider_name(name: &str) -> Option<String> {
    crate::check_name("name", name).ok()
}

impl Accounts {
    /// Uses the provider the environment sets, or the one Settings saved
    /// when it sets none. Called at every start, before anyone signs in. No
    /// one is there to ask, so nothing is deleted: a provider not in use
    /// keeps its links and choices for when it's back.
    pub async fn use_configured_provider(&self, configured: Option<ConfiguredProvider>) -> Result<(), AccountsError> {
        let rows = self.all_provider_rows().await?;
        let kind = configured.as_ref().map(|c| c.kind);
        let found = configured.as_ref().and_then(|c| {
            let same = |row: &&ProviderRow| {
                row.kind == c.kind && self.kind(c.kind).is_some_and(|k| k.same_provider(&row.settings, &c.settings))
            };
            // Settings' own first.
            rows.iter().filter(same).max_by_key(|row| row.saved)
        });
        let mut tx = self.inner.db.write().await?;
        let id = match (&configured, found) {
            (None, _) => None,
            (Some(_), Some(row)) if row.saved => Some(row.id),
            (Some(c), found) => {
                let id = found.map_or_else(|| self.inner.context.new_id(), |row| row.id);
                let (settings, now) = (c.settings.to_string(), self.now());
                sqlx::query!(
                    "INSERT INTO sign_in_providers (id, kind, name, enabled, settings, address, created, saved)
                     VALUES (?1, ?2, ?3, 1, ?4, '', ?5, 0)
                     ON CONFLICT (id) DO UPDATE SET name = excluded.name, settings = excluded.settings",
                    id,
                    c.kind,
                    c.name,
                    settings,
                    now
                )
                .execute(&mut *tx)
                .await?;
                Some(id)
            }
        };
        // Of the kind it sets, that one alone; of the others, Settings' own.
        sqlx::query!("UPDATE sign_in_providers SET in_use = IIF(kind = ?1, id = ?2, saved)", kind, id)
            .execute(&mut *tx)
            .await?;
        // As turning a provider off does.
        sqlx::query!(
            "UPDATE sign_in_links SET admin_until = NULL
             WHERE admin_until IS NOT NULL AND provider_id IN (SELECT id FROM sign_in_providers WHERE in_use = 0)"
        )
        .execute(&mut *tx)
        .await?;
        crate::two_step::password_sign_in_holds(&mut tx).await?;
        tx.commit().await?;

        for row in
            rows.iter().filter(|row| row.in_use && Some(row.id) != id && (!row.saved || Some(&*row.kind) == kind))
        {
            audit(row.id, None, "the environment changed the provider: this one's links are kept, and not used");
        }
        for row in rows.iter().filter(|row| !row.in_use && (Some(row.id) == id || (id.is_none() && row.saved))) {
            audit(row.id, None, "the environment changed the provider: this one's links are used again");
        }
        *lock(&self.sso().configured) = id.zip(configured).map(|(row, provider)| InUse { row, provider });
        Ok(())
    }

    /// Bosh's address, now and as it changes: where sign-ins through the
    /// configured provider start and end. The last one is kept for when
    /// Bosh has none.
    pub async fn sign_in_at(&self, address: Option<String>) -> Result<(), AccountsError> {
        lock(&self.sso().address).clone_from(&address);
        let Some(address) = address else { return Ok(()) };
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE sign_in_providers SET address = ?1 WHERE saved = 0 AND address != ?1", address)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Asks a provider whether it answers as itself, and notes its state.
    /// The configured one's settings are then as it answered (its issuer
    /// may have been typed without the slash the provider's own ends in).
    pub(super) async fn ask_provider(&self, row: &ProviderRow) -> Result<(), KindError> {
        let Some(kind) = self.kind(&row.kind) else { return Err(KindError::Setting("kind")) };
        match kind.check(&row.settings).await {
            Ok(settings) => {
                if let Some(in_use) = lock(&self.sso().configured).as_mut().filter(|c| c.row == row.id) {
                    in_use.provider.settings = settings;
                }
                self.provider_answered(row, Some(ProviderState::Working)).await;
                Ok(())
            }
            Err(err) => {
                self.provider_answered(row, ProviderState::of(&err)).await;
                Err(err)
            }
        }
    }

    /// Checks the provider in use again, for the owner.
    pub async fn check_sign_in_provider(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
    ) -> Result<super::ProviderView, AccountsError> {
        self.owner_only(viewer).await?;
        let row = self.provider_row(id).await?.ok_or(AccountsError::NotFound)?;
        self.ask_provider(&row).await.map_err(AccountsError::Provider)?;
        let row = self.provider_row(id).await?.ok_or(AccountsError::NotFound)?;
        self.provider_view(row).await
    }

    /// Checks the configured provider after a start: false when it should
    /// be asked again, as it may be starting too.
    pub async fn check_configured_provider(&self) -> bool {
        let Some(id) = lock(&self.sso().configured).as_ref().map(|c| c.row) else { return true };
        let row = match self.provider_row(id).await {
            Ok(Some(row)) => row,
            Ok(None) => return true,
            Err(err) => {
                tracing::warn!("the sign-in provider the environment sets can't be checked: {err}");
                return false;
            }
        };
        match self.ask_provider(&row).await {
            Ok(()) => {
                tracing::info!(provider = %id, "the sign-in provider the environment sets answers");
                true
            }
            Err(err) => {
                tracing::warn!(provider = %id, "the sign-in provider the environment sets: {err}");
                false
            }
        }
    }

    /// Whether the environment sets the provider of `kind`.
    pub(super) fn configured_kind(&self, kind: &str) -> bool {
        lock(&self.sso().configured).as_ref().is_some_and(|c| c.provider.kind == kind)
    }
}
