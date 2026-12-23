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
    /// Bosh's address, where its sign-ins start and end.
    address: Option<String>,
    /// How it answered since the start, and when: a start may bring another
    /// secret, and Settings' own provider keeps its own state.
    answered: Option<(ProviderState, i64)>,
}

impl InUse {
    /// Puts what the environment sets over what its row holds, and Bosh's
    /// address over the one saved with it.
    pub(super) fn over(&self, row: &mut ProviderRow) {
        if row.id != self.row {
            return;
        }
        row.configured = Some(self.provider.secret.clone());
        row.name.clone_from(&self.provider.name);
        row.settings.clone_from(&self.provider.settings);
        if let Some(address) = &self.address {
            row.address.clone_from(address);
        }
        (row.state, row.state_at) = self.answered.unzip();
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
            (Some(_), Some(row)) => Some(row.id),
            (Some(c), None) => {
                let (id, settings, now) = (self.inner.context.new_id(), c.settings.to_string(), self.now());
                sqlx::query!(
                    "INSERT INTO sign_in_providers (id, kind, name, settings, address, created, enabled, saved)
                     VALUES (?1, ?2, ?3, ?4, '', ?5, 1, 0)",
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

        for row in &rows {
            let used = if Some(&*row.kind) == kind { Some(row.id) == id } else { row.saved };
            match (row.in_use, used) {
                (true, false) => {
                    audit(
                        row.id,
                        None,
                        "the environment changed the provider: this one's links are kept, and not used",
                    );
                }
                (false, true) => {
                    audit(row.id, None, "the environment changed the provider: this one's links are used again");
                }
                _ => {}
            }
        }
        *lock(&self.sso().configured) =
            id.zip(configured).map(|(row, provider)| InUse { row, provider, address: None, answered: None });
        Ok(())
    }

    /// Bosh's address, now and as it changes: where sign-ins through the
    /// configured provider start and end. The last one is kept for when
    /// Bosh has none.
    pub(crate) async fn sign_in_at(&self, address: Option<&str>) -> Result<(), AccountsError> {
        match lock(&self.sso().configured).as_mut() {
            Some(in_use) => in_use.address = address.map(str::to_owned),
            None => return Ok(()),
        }
        let Some(address) = address else { return Ok(()) };
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE sign_in_providers SET address = ?1 WHERE saved = 0 AND address != ?1", address)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Asks a provider whether it answers as itself, and notes its state.
    pub(super) async fn ask_provider(&self, row: &ProviderRow) -> Result<(), KindError> {
        let Some(kind) = self.kind(&row.kind) else { return Err(KindError::Setting("kind")) };
        let answer = kind.check(&row.settings).await;
        let state = match &answer {
            // A check doesn't use the client secret: only a sign-in shows
            // that it's taken again.
            Ok(_) if row.state == Some(ProviderState::TurnedDown) => None,
            Ok(_) => Some(ProviderState::Working),
            Err(KindError::Refused(_)) => Some(ProviderState::Unsuitable),
            Err(err) => ProviderState::of(err),
        };
        self.provider_answered(row, state).await;
        answer.map(drop)
    }

    /// Checks the provider in use again, for the owner.
    pub async fn check_sign_in_provider(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
    ) -> Result<super::ProviderView, AccountsError> {
        self.owner_only(viewer).await?;
        let row = self.provider_row(id).await?.ok_or(AccountsError::NotFound)?;
        self.open_secret(&row)?;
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

    /// Notes how the configured provider answered: false when `provider`
    /// isn't it.
    pub(super) fn configured_answered(&self, provider: Uuid, state: ProviderState) -> bool {
        let now = self.now();
        let mut configured = lock(&self.sso().configured);
        let in_use = configured.as_mut().filter(|c| c.row == provider);
        in_use.map(|c| c.answered = Some((state, now))).is_some()
    }

    /// The name the environment gives `provider`, when it sets it.
    pub(super) fn configured_name(&self, provider: Uuid) -> Option<String> {
        lock(&self.sso().configured).as_ref().filter(|c| c.row == provider).map(|c| c.provider.name.clone())
    }
}
