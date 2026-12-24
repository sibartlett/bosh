//! Providers' settings, set up by the owner, and the links from their
//! people to accounts here: listing them, and unlinking
//! (accounts.md#openid-connect).

use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    KindError, NewAccounts, ProviderState, StartingLimits, TAILSCALE, audit,
    flows::{lock, own_account},
    redirect_address, saved_address,
};
use crate::{Accounts, AccountsError, Clash, Forbid, InvitationLimits, Refused, Role, SessionViewer, check_name};

/// The longest group name, in characters.
pub const GROUP_AT_MOST: usize = 256;

/// A provider's row.
pub(crate) struct ProviderRow {
    pub(crate) id: Uuid,
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) enabled: bool,
    pub(crate) settings: serde_json::Value,
    /// This server's address, where it starts and ends; empty while the
    /// environment sets the provider and Bosh has none.
    pub(crate) address: String,
    secret: Option<seal::Sealed>,
    /// The client secret, when the environment sets the provider.
    pub(crate) configured: Option<Zeroizing<String>>,
    /// Settings saved it: not only the environment.
    pub(super) saved: bool,
    /// Not set aside for one the environment sets.
    pub(super) in_use: bool,
    pub(crate) new_accounts: NewAccounts,
    pub(crate) new_accounts_group: Option<String>,
    pub(crate) starting: StartingLimits,
    pub(crate) admin_group: Option<String>,
    pub(crate) sign_out_there: bool,
    pub(super) state: Option<ProviderState>,
    pub(super) state_at: Option<i64>,
}

/// A provider, as Settings → Users → Sign-in shows it: never its secret.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderView {
    pub id: Uuid,
    pub kind: String,
    /// Its name, for its button.
    pub name: String,
    pub enabled: bool,
    pub settings: serde_json::Value,
    /// The environment sets it, so Settings can't change it: only the
    /// sign-in choices.
    pub configured: bool,
    /// This server's saved address; empty while the environment sets the
    /// provider and Bosh has none.
    pub address: String,
    /// The redirect address made from it, to copy to the provider.
    pub redirect: String,
    /// A client secret is saved (it's never shown).
    pub has_secret: bool,
    pub new_accounts: NewAccounts,
    /// The group automatic accounts are made for, kept when another choice
    /// is made.
    pub new_accounts_group: Option<String>,
    pub starting: StartingLimits,
    pub admin_group: Option<String>,
    pub sign_out_there: bool,
    /// How it last answered, and when; none before it has.
    pub state: Option<(ProviderState, i64)>,
    /// How many accounts are linked through it.
    pub linked: i64,
    /// The accounts linked through it with no password, by name.
    pub without_password: Vec<String>,
}

/// Who a provider's kind is the only way in for, by name: accounts with no
/// password, no passkey that works and no other link that signs them in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnlyWayInFor {
    /// Linked to the provider in use, on or off: without it, they can't
    /// sign in.
    pub used: Vec<String>,
    /// Linked only to one that isn't used now, so they can't sign in.
    pub unused: Vec<String>,
}

/// A provider set up or changed by the owner: Check and save.
#[derive(Debug, Clone)]
pub struct ProviderForm {
    pub kind: String,
    pub name: String,
    pub address: String,
    pub settings: serde_json::Value,
    /// A new client secret; none keeps the saved one.
    pub secret: Option<Zeroizing<String>>,
    /// The owner agreed that a new issuer unlinks every account linked to
    /// the old one.
    pub unlink: bool,
}

/// A change to a provider's sign-in choices, each saving on its own.
#[derive(Debug, Clone, Default)]
pub struct ProviderChange {
    pub enabled: Option<bool>,
    pub new_accounts: Option<NewAccountsChange>,
    /// The administrators' group; `Some(None)` for none.
    pub admin_group: Option<Option<String>>,
    pub sign_out_there: Option<bool>,
}

/// Who gets an account at a first sign-in, and what they start with.
#[derive(Debug, Clone, Default)]
pub struct NewAccountsChange {
    pub who: NewAccounts,
    pub group: Option<String>,
    pub starting: StartingLimits,
    /// The owner confirmed that the provider's own rules limit who reaches
    /// Bosh: needed to turn on accounts for anyone.
    pub anyone_confirmed: bool,
}

/// A way in for the sign-in page: a provider that's on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    pub provider: Uuid,
    pub kind: String,
    pub name: String,
    /// This server's saved address, where it starts and ends.
    pub address: String,
}

/// A link, as Account → Sign-in and an account's page show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkView {
    pub provider: Uuid,
    pub kind: String,
    pub provider_name: String,
    /// The provider's name for the person.
    pub name: String,
    pub created: i64,
    pub last_used: Option<i64>,
    /// The sessions it signed in that are still signed in, but the one
    /// asking.
    pub sessions: i64,
    /// It can be unlinked now: the account keeps another way in.
    pub can_unlink: bool,
}

/// Account → Sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnSignIn {
    /// The account has a password.
    pub password: bool,
    pub links: Vec<LinkView>,
}

/// A group's name as it's kept: trimmed, 1 to 256 characters, nothing
/// unprintable.
fn check_group(field: &'static str, group: Option<String>) -> Result<Option<String>, AccountsError> {
    let Some(group) = group.map(|g| g.trim().to_owned()).filter(|g| !g.is_empty()) else { return Ok(None) };
    if group.chars().count() > GROUP_AT_MOST || group.chars().any(char::is_control) {
        return Err(AccountsError::Invalid { field, why: Refused::Group });
    }
    Ok(Some(group))
}

impl Accounts {
    pub(crate) async fn provider_row(&self, id: Uuid) -> Result<Option<ProviderRow>, AccountsError> {
        Ok(self.provider_rows().await?.into_iter().find(|p| p.id == id))
    }

    /// The providers in use.
    async fn provider_rows(&self) -> Result<Vec<ProviderRow>, AccountsError> {
        let mut rows = self.all_provider_rows().await?;
        rows.retain(|p| p.in_use);
        Ok(rows)
    }

    /// Every provider, those set aside too, the one the environment sets
    /// as it sets it.
    pub(super) async fn all_provider_rows(&self) -> Result<Vec<ProviderRow>, AccountsError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", kind, name, enabled AS "enabled: bool", settings, address,
                      secret_nonce, secret_sealed, new_accounts, new_accounts_group, new_accounts_limits,
                      admin_group, sign_out_there AS "sign_out_there: bool", state, state_at,
                      saved AS "saved: bool", in_use AS "in_use: bool"
               FROM sign_in_providers ORDER BY created, id"#
        )
        .fetch_all(self.inner.db.read())
        .await?;
        let mut rows: Vec<ProviderRow> = rows
            .into_iter()
            .map(|r| ProviderRow {
                id: r.id,
                kind: r.kind,
                name: r.name,
                enabled: r.enabled,
                // Kept by this server: an unreadable one reads as none.
                settings: serde_json::from_str(&r.settings).unwrap_or_default(),
                address: r.address,
                secret: match (r.secret_nonce, r.secret_sealed) {
                    (Some(nonce), Some(sealed)) => Some(seal::Sealed { nonce, sealed }),
                    _ => None,
                },
                new_accounts: NewAccounts::from_name(&r.new_accounts),
                new_accounts_group: r.new_accounts_group,
                // Unreadable limits start nobody anywhere: every library would
                // be more than was chosen, so none is.
                starting: serde_json::from_str(&r.new_accounts_limits).unwrap_or_else(|err| {
                    tracing::warn!(provider = %r.id, "automatic accounts' starting limits can't be read: {err}");
                    StartingLimits { libraries: Some(Vec::new()), ..StartingLimits::default() }
                }),
                admin_group: r.admin_group,
                sign_out_there: r.sign_out_there,
                state: r.state.as_deref().and_then(ProviderState::from_name),
                state_at: r.state_at,
                configured: None,
                saved: r.saved,
                in_use: r.in_use,
            })
            .collect();
        if let Some(configured) = lock(&self.sso().configured).as_ref() {
            rows.iter_mut().for_each(|row| configured.over(row));
        }
        Ok(rows)
    }

    /// The provider of `kind` the settings show: the first set up.
    async fn provider_of_kind(&self, kind: &str) -> Result<Option<ProviderRow>, AccountsError> {
        Ok(self.provider_rows().await?.into_iter().find(|p| p.kind == kind))
    }

    /// The id of the provider of `kind` the settings show, if one is set up:
    /// for changing it, so for the owner only.
    pub async fn sign_in_provider_id(&self, viewer: &SessionViewer, kind: &str) -> Result<Option<Uuid>, AccountsError> {
        self.owner_held(viewer)?;
        Ok(self.provider_of_kind(kind).await?.map(|p| p.id))
    }

    /// The ways in the sign-in page offers: the providers that are on, whose
    /// kind this server has, and that have an address to come back to.
    pub async fn sign_in_ways(&self) -> Result<Vec<Way>, AccountsError> {
        Ok(self
            .provider_rows()
            .await?
            .into_iter()
            .filter(|p| p.enabled && !p.address.is_empty() && self.kind(&p.kind).is_some())
            .map(|p| Way { provider: p.id, kind: p.kind, name: p.name, address: p.address })
            .collect())
    }

    /// The provider of `kind`, as Settings → Users → Sign-in shows it, to
    /// administrators: only the owner changes it.
    pub async fn sign_in_provider(
        &self,
        viewer: &SessionViewer,
        kind: &str,
    ) -> Result<Option<ProviderView>, AccountsError> {
        self.administration(viewer).await?;
        match self.provider_of_kind(kind).await? {
            Some(row) => Ok(Some(self.provider_view(row).await?)),
            None => Ok(None),
        }
    }

    pub(super) async fn provider_view(&self, row: ProviderRow) -> Result<ProviderView, AccountsError> {
        let linked = sqlx::query_scalar!("SELECT COUNT(*) FROM sign_in_links WHERE provider_id = ?1", row.id)
            .fetch_one(self.inner.db.read())
            .await?;
        let without_password = self.passwordless_linked(row.id).await?;
        Ok(ProviderView {
            redirect: if row.address.is_empty() { String::new() } else { redirect_address(&row.address) },
            configured: row.configured.is_some(),
            id: row.id,
            kind: row.kind,
            name: row.name,
            enabled: row.enabled,
            settings: row.settings,
            address: row.address,
            has_secret: row.configured.is_some() || row.secret.is_some(),
            new_accounts: row.new_accounts,
            new_accounts_group: row.new_accounts_group,
            starting: row.starting,
            admin_group: row.admin_group,
            sign_out_there: row.sign_out_there,
            state: row.state.zip(row.state_at),
            linked,
            without_password,
        })
    }

    /// Who the provider of `kind` is the only way in for: for
    /// administrators, whom the caller has checked. A Tailscale link counts
    /// as another way in only when Tailscale signs people in now
    /// (`tailscale`), which the API can ask it.
    pub async fn only_way_in_for(&self, kind: &str, tailscale: bool) -> Result<OnlyWayInFor, AccountsError> {
        let rows = sqlx::query!(
            r#"SELECT a.name AS "name!", a.disabled AS "disabled!: bool", MAX(p.in_use) AS "used!: bool"
               FROM accounts a
               JOIN sign_in_links l ON l.account_id = a.id
               JOIN sign_in_providers p ON p.id = l.provider_id AND p.kind = ?1
               WHERE a.password_hash IS NULL
                 AND NOT EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = a.id)
                 AND NOT EXISTS (SELECT 1 FROM sign_in_links ol JOIN sign_in_providers_on o ON o.id = ol.provider_id
                                 WHERE ol.account_id = a.id AND o.kind <> ?1 AND (o.kind <> ?2 OR ?3))
               GROUP BY a.id ORDER BY a.name"#,
            kind,
            TAILSCALE,
            tailscale
        )
        .fetch_all(self.inner.db.read())
        .await?;
        let mut only = OnlyWayInFor::default();
        for row in rows {
            if row.used {
                only.used.push(row.name);
            } else if !row.disabled {
                only.unused.push(row.name);
            }
        }
        Ok(only)
    }

    /// The accounts linked through `provider` that have no password, by
    /// name.
    async fn passwordless_linked(&self, provider: Uuid) -> Result<Vec<String>, AccountsError> {
        Ok(sqlx::query_scalar!(
            "SELECT a.name FROM sign_in_links l JOIN accounts a ON a.id = l.account_id
             WHERE l.provider_id = ?1 AND a.password_hash IS NULL ORDER BY a.name",
            provider
        )
        .fetch_all(self.inner.db.read())
        .await?)
    }

    /// Only the owner sets providers up, with administration confirmed:
    /// the provider decides who signs in as whom, and who is an
    /// administrator.
    pub async fn owner_only(&self, viewer: &SessionViewer) -> Result<(), AccountsError> {
        if viewer.role != Role::Owner {
            return Err(AccountsError::Forbidden(Forbid::OwnerOnly));
        }
        self.administration(viewer).await
    }

    /// [`Self::owner_only`], without counting as using administration:
    /// before what checks and counts it.
    pub fn owner_held(&self, viewer: &SessionViewer) -> Result<(), AccountsError> {
        if viewer.role != Role::Owner {
            return Err(AccountsError::Forbidden(Forbid::OwnerOnly));
        }
        self.administration_held(viewer)
    }

    /// Opens a provider's client secret for one use.
    pub(crate) fn open_secret(&self, row: &ProviderRow) -> Result<Option<Zeroizing<String>>, AccountsError> {
        if let Some(secret) = &row.configured {
            return Ok(Some(secret.clone()));
        }
        let Some(sealed) = &row.secret else { return Ok(None) };
        super::open_text(&self.sso().sealer, row.id.as_bytes(), sealed)
            // Sealed with another secret.key: it's entered again.
            .ok_or(AccountsError::Provider(KindError::Setting("client_secret")))
            .map(Some)
    }

    fn seal_secret(&self, provider: Uuid, secret: &str) -> Result<seal::Sealed, AccountsError> {
        self.seal_text(&self.sso().sealer, provider.as_bytes(), secret)
            .ok_or(AccountsError::Provider(KindError::Setting("client_secret")))
    }

    /// Notes how a provider answered, for its state in the settings, when
    /// that changed (since when it's been so): a note that can't be
    /// written is let go.
    pub(crate) async fn provider_answered(&self, row: &ProviderRow, state: Option<ProviderState>) {
        let Some(state) = state.filter(|s| row.state != Some(*s)) else { return };
        if self.configured_answered(row.id, state) {
            return;
        }
        let (provider, state) = (row.id, state.name());
        let now = self.now();
        let written = async {
            let mut tx = self.inner.db.write().await?;
            sqlx::query!("UPDATE sign_in_providers SET state = ?2, state_at = ?3 WHERE id = ?1", provider, state, now)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok::<_, AccountsError>(())
        };
        if let Err(err) = written.await {
            tracing::warn!(provider = %provider, "can't note how a provider answered: {err}");
        }
    }

    /// Sets a provider up, or changes its settings: Check and save. Saved
    /// only when the provider answers as itself; then it's on. A new
    /// issuer is another provider: it unlinks every account linked to the
    /// old one, so the owner agrees first (`form.unlink`) when any are.
    pub async fn save_sign_in_provider(
        &self,
        viewer: &SessionViewer,
        form: ProviderForm,
    ) -> Result<ProviderView, AccountsError> {
        self.owner_only(viewer).await?;
        let existing = self.provider_of_kind(&form.kind).await?;
        if existing.as_ref().is_some_and(|row| row.configured.is_some()) {
            return Err(AccountsError::Conflict(Clash::SetByEnvironment));
        }
        let kind = self.kind(&form.kind).ok_or(AccountsError::Invalid { field: "kind", why: Refused::Kind })?;
        let name = check_name("name", &form.name)?;
        let address =
            saved_address(&form.address).ok_or(AccountsError::Invalid { field: "address", why: Refused::Address })?;
        let settings = kind.check(&form.settings).await.map_err(AccountsError::Provider)?;
        let same = existing.as_ref().is_some_and(|old| kind.same_provider(&old.settings, &settings));
        let secret: Option<Zeroizing<String>> = match (form.secret.filter(|s| !s.trim().is_empty()), &existing) {
            (Some(secret), _) => Some(Zeroizing::new(secret.trim().to_owned())),
            // The old issuer's secret is never sent to another one.
            (None, Some(_)) if !same => {
                return Err(AccountsError::Invalid { field: "secret", why: Refused::NewIssuerSecret });
            }
            (None, Some(old)) => self.open_secret(old)?,
            (None, None) => None,
        };
        let now = self.now();
        let settings_json = settings.to_string();
        // One the environment set before, with the links made then.
        let rows = self.all_provider_rows().await?;
        let before = rows
            .iter()
            .find(|row| !row.in_use && row.kind == form.kind && kind.same_provider(&row.settings, &settings))
            .map(|row| row.id);
        let mut tx = self.inner.db.write().await?;
        let mut replaced = None;
        let id = match &existing {
            Some(old) if same => old.id,
            old => {
                let linked = match old {
                    Some(old) => {
                        sqlx::query_scalar!("SELECT COUNT(*) FROM sign_in_links WHERE provider_id = ?1", old.id)
                            .fetch_one(&mut *tx)
                            .await?
                    }
                    None => 0,
                };
                if linked > 0 && !form.unlink {
                    return Err(AccountsError::Conflict(Clash::IssuerChange));
                }
                let id = match before {
                    Some(id) => id,
                    None => {
                        let id = self.inner.context.new_id();
                        sqlx::query!(
                            "INSERT INTO sign_in_providers (id, kind, name, settings, address, created)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                            id,
                            form.kind,
                            name,
                            settings_json,
                            address,
                            now
                        )
                        .execute(&mut *tx)
                        .await?;
                        id
                    }
                };
                if let Some(old) = old {
                    // The sign-in choices stay the owner's, for the new issuer.
                    let (who, starting) =
                        (old.new_accounts.name(), serde_json::to_string(&old.starting).unwrap_or_default());
                    sqlx::query!(
                        "UPDATE sign_in_providers SET new_accounts = ?2, new_accounts_group = ?3,
                                new_accounts_limits = ?4, admin_group = ?5, sign_out_there = ?6 WHERE id = ?1",
                        id,
                        who,
                        old.new_accounts_group,
                        starting,
                        old.admin_group,
                        old.sign_out_there
                    )
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query!("DELETE FROM sign_in_providers WHERE id = ?1", old.id).execute(&mut *tx).await?;
                    replaced = Some((old.id, linked));
                }
                id
            }
        };
        let sealed = secret.as_deref().map(|s| self.seal_secret(id, s)).transpose()?;
        let (nonce, sealed) = sealed.map(|s| (s.nonce, s.sealed)).unzip();
        sqlx::query!(
            "UPDATE sign_in_providers SET name = ?2, address = ?3, settings = ?4, enabled = 1, saved = 1, in_use = 1,
                    state = 'working', state_at = ?5, secret_nonce = ?6, secret_sealed = ?7 WHERE id = ?1",
            id,
            name,
            address,
            settings_json,
            now,
            nonce,
            sealed
        )
        .execute(&mut *tx)
        .await?;
        crate::two_step::password_sign_in_holds(&mut tx).await?;
        tx.commit().await?;
        if let Some((old, linked)) = replaced {
            audit(old, None, &format!("a new issuer replaced the provider, unlinking {linked} accounts"));
        }
        tracing::info!(provider = %id, by = %viewer.account, "a sign-in provider was saved");
        let row = self.provider_row(id).await?.ok_or(AccountsError::NotFound)?;
        self.provider_view(row).await
    }

    /// Changes a provider's sign-in choices: on or off, automatic
    /// accounts, the administrators' group, signing out there too.
    pub async fn change_sign_in_provider(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
        change: ProviderChange,
    ) -> Result<ProviderView, AccountsError> {
        self.owner_only(viewer).await?;
        let row = self.provider_row(id).await?.ok_or(AccountsError::NotFound)?;
        let new_accounts = match change.new_accounts {
            Some(new) => {
                let group = check_group("group", new.group)?;
                if new.who == NewAccounts::Group && group.is_none() {
                    return Err(AccountsError::Invalid { field: "group", why: Refused::Group });
                }
                // With open sign-up at the provider, anyone could make
                // themselves an account: the owner confirms it doesn't.
                if new.who == NewAccounts::Anyone && row.new_accounts != NewAccounts::Anyone && !new.anyone_confirmed {
                    return Err(AccountsError::Conflict(Clash::AnyoneUnconfirmed));
                }
                // Checked as an invitation's limits are.
                let limits = InvitationLimits {
                    libraries: new.starting.libraries.clone(),
                    age_limit: new.starting.age_limit.clone(),
                    ..InvitationLimits::default()
                };
                let now = ::limits::Month::now(&self.inner.context);
                let checked = limits.checked(now).map_err(|(field, why)| AccountsError::Invalid { field, why })?;
                let starting = StartingLimits {
                    libraries: checked.libraries,
                    age_limit: checked.age_limit,
                    home: new.starting.home,
                };
                // A group typed before is kept when another choice is made.
                Some((new.who, group.or(row.new_accounts_group.clone()), starting))
            }
            None => None,
        };
        let admin_group = change.admin_group.map(|g| check_group("admin_group", g)).transpose()?;
        let mut tx = self.inner.db.write().await?;
        if let Some(enabled) = change.enabled {
            sqlx::query!("UPDATE sign_in_providers SET enabled = ?2 WHERE id = ?1", id, enabled)
                .execute(&mut *tx)
                .await?;
            // Turning it off ends the group's grants; turning it back on
            // doesn't bring them back before the provider answers again.
            if !enabled {
                sqlx::query!("UPDATE sign_in_links SET admin_until = NULL WHERE provider_id = ?1", id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        if let Some((who, group, starting)) = &new_accounts {
            let (who, starting) = (who.name(), serde_json::to_string(starting).unwrap_or_default());
            sqlx::query!(
                "UPDATE sign_in_providers SET new_accounts = ?2, new_accounts_group = ?3, new_accounts_limits = ?4
                 WHERE id = ?1",
                id,
                who,
                group,
                starting
            )
            .execute(&mut *tx)
            .await?;
        }
        if let Some(group) = &admin_group {
            sqlx::query!("UPDATE sign_in_providers SET admin_group = ?2 WHERE id = ?1", id, group)
                .execute(&mut *tx)
                .await?;
            // A new group's grants start at the provider's next answer.
            if *group != row.admin_group {
                sqlx::query!("UPDATE sign_in_links SET admin_until = NULL WHERE provider_id = ?1", id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        if let Some(there) = change.sign_out_there {
            sqlx::query!("UPDATE sign_in_providers SET sign_out_there = ?2 WHERE id = ?1", id, there)
                .execute(&mut *tx)
                .await?;
            // Off, the hints its sessions kept for it go.
            if !there {
                sqlx::query!(
                    "UPDATE sessions SET sign_out_hint_nonce = NULL, sign_out_hint_sealed = NULL
                     WHERE link_id IN (SELECT id FROM sign_in_links WHERE provider_id = ?1)",
                    id
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        crate::two_step::password_sign_in_holds(&mut tx).await?;
        tx.commit().await?;
        tracing::info!(provider = %id, by = %viewer.account, "a sign-in provider's choices were changed");
        let row = self.provider_row(id).await?.ok_or(AccountsError::NotFound)?;
        self.provider_view(row).await
    }

    /// Removes a provider: it unlinks everyone linked through it. Accounts
    /// with a password sign in with it; the rest get a password from an
    /// administrator.
    pub async fn remove_sign_in_provider(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        self.owner_only(viewer).await?;
        let row = self.provider_row(id).await?.ok_or(AccountsError::NotFound)?;
        if row.configured.is_some() {
            return Err(AccountsError::Conflict(Clash::SetByEnvironment));
        }
        let mut tx = self.inner.db.write().await?;
        let removed = sqlx::query!("DELETE FROM sign_in_providers WHERE id = ?1", id).execute(&mut *tx).await?;
        if removed.rows_affected() == 0 {
            return Err(AccountsError::NotFound);
        }
        crate::two_step::password_sign_in_holds(&mut tx).await?;
        tx.commit().await?;
        audit(id, None, "the provider was removed, unlinking everyone linked through it");
        Ok(())
    }

    /// The link of `account` through `provider`, if it has one.
    pub(crate) async fn link_of(&self, provider: Uuid, account: Uuid) -> Result<Option<Uuid>, AccountsError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM sign_in_links WHERE provider_id = ?1 AND account_id = ?2"#,
            provider,
            account
        )
        .fetch_optional(self.inner.db.read())
        .await?)
    }

    /// `account`'s links through providers in use, as `asking` (a session, left out of the counts)
    /// sees them.
    async fn links(&self, account: Uuid, asking: Option<Uuid>) -> Result<Vec<LinkView>, AccountsError> {
        let rows = sqlx::query!(
            r#"SELECT l.provider_id AS "provider!: Uuid", p.kind, p.name AS provider_name, l.name, l.created,
                      l.last_used, a.password_hash IS NOT NULL AS "password!: bool",
                      a.password_hash IS NOT NULL
                          AND ((SELECT password_sign_in FROM sign_in_settings WHERE id = 1) = 1
                               OR EXISTS (SELECT 1 FROM password_sign_in_stays_on)
                               OR EXISTS (SELECT 1 FROM profiles o WHERE o.account_id = a.id AND o.role = 1))
                          AS "password_signs_in!: bool",
                      (SELECT COUNT(*) FROM sessions s WHERE s.link_id = l.id AND (?2 IS NULL OR s.id != ?2)) AS "sessions!: i64"
               FROM sign_in_links l JOIN sign_in_providers p ON p.id = l.provider_id JOIN accounts a ON a.id = l.account_id
               WHERE l.account_id = ?1 AND p.in_use = 1 ORDER BY p.created, p.id"#,
            account,
            asking
        )
        .fetch_all(self.inner.db.read())
        .await?;
        // Ways in that count: a password that signs in (password sign-in
        // is on, or it's the owner's), and links of every kind but
        // Tailscale's, which names a device, not a person.
        let counted = rows.iter().filter(|r| r.kind != "tailscale").count();
        Ok(rows
            .iter()
            .map(|r| LinkView {
                provider: r.provider,
                kind: r.kind.clone(),
                provider_name: self.configured_name(r.provider).unwrap_or_else(|| r.provider_name.clone()),
                name: r.name.clone(),
                created: r.created,
                last_used: r.last_used,
                sessions: r.sessions,
                can_unlink: r.password_signs_in || r.kind == "tailscale" || counted > 1,
            })
            .collect())
    }

    /// Account → Sign-in: whether the account has a password, and its
    /// links. The account's main profile's.
    pub async fn own_sign_in(&self, viewer: &SessionViewer) -> Result<OwnSignIn, AccountsError> {
        if !viewer.main {
            return Err(AccountsError::Forbidden(Forbid::MainProfileOnly));
        }
        let password = sqlx::query_scalar!(
            r#"SELECT password_hash IS NOT NULL AS "password!: bool" FROM accounts WHERE id = ?1"#,
            viewer.account
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        Ok(OwnSignIn { password, links: self.links(viewer.account, Some(viewer.session)).await? })
    }

    /// Another account's links, for an administrator who manages it.
    pub async fn account_links(&self, viewer: &SessionViewer, account: Uuid) -> Result<Vec<LinkView>, AccountsError> {
        if !viewer.role.is_admin() {
            return Err(AccountsError::NotFound);
        }
        let target = self.account_row(account).await?;
        self.manage(viewer, &target).await?;
        self.links(account, None).await
    }

    /// Unlinks `account`'s link through `provider`: by the person, from
    /// Account → Sign-in after confirming it's them, or by an
    /// administrator who manages the account. The provider's link of an
    /// account with no other way in can't be unlinked until it has a
    /// password. With `sign_out`, the sessions it signed in end too, but
    /// the asker's own. How many ended.
    pub async fn unlink(
        &self,
        viewer: &SessionViewer,
        account: Uuid,
        provider: Uuid,
        sign_out: bool,
    ) -> Result<u64, AccountsError> {
        if viewer.account == account {
            own_account(viewer)?;
        } else {
            if !viewer.role.is_admin() {
                return Err(AccountsError::NotFound);
            }
            let target = self.account_row(account).await?;
            self.manage(viewer, &target).await?;
        }
        let links = self.links(account, None).await?;
        let link = links.iter().find(|l| l.provider == provider).ok_or(AccountsError::NotFound)?;
        if !link.can_unlink {
            let password = sqlx::query_scalar!(
                r#"SELECT password_hash IS NOT NULL AS "password!: bool" FROM accounts WHERE id = ?1"#,
                account
            )
            .fetch_one(self.inner.db.read())
            .await?;
            return Err(AccountsError::Conflict(if password { Clash::OnlyWayInWhileOff } else { Clash::OnlyWayIn }));
        }
        let mut tx = self.inner.db.write().await?;
        let id = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM sign_in_links WHERE provider_id = ?1 AND account_id = ?2"#,
            provider,
            account
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::NotFound)?;
        let ended = if sign_out {
            let devices = sqlx::query_scalar!(
                "DELETE FROM sessions WHERE link_id = ?1 AND id != ?2 RETURNING sign_in_device",
                id,
                viewer.session
            )
            .fetch_all(&mut *tx)
            .await?;
            let ended = devices.len() as u64;
            crate::alerts::forget_devices(&mut tx, account, devices).await?;
            ended
        } else {
            0
        };
        sqlx::query!("DELETE FROM sign_in_links WHERE id = ?1", id).execute(&mut *tx).await?;
        // What was confirmed through a provider ends: which one isn't kept.
        sqlx::query!(
            "UPDATE sessions SET email_until = 0, email_second = 0,
                    confirmed_until = IIF(confirmed_by_link, 0, confirmed_until)
             WHERE account_id = ?1",
            account
        )
        .execute(&mut *tx)
        .await?;
        // While password sign-in is off, every account but the owner's
        // keeps a way in other than its password.
        let password_only = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM password_only_accounts WHERE account_id = ?1)
                      AND EXISTS (SELECT 1 FROM sign_in_settings WHERE id = 1 AND password_sign_in = 0)
                      AS "refused!: bool""#,
            account
        )
        .fetch_one(&mut *tx)
        .await?;
        if password_only {
            return Err(AccountsError::Conflict(Clash::OnlyWayInWhileOff));
        }
        tx.commit().await?;
        let by = if viewer.account == account { "by the person" } else { "by an administrator" };
        audit(provider, Some(account), &format!("unlinked {by}, signing out {ended} sessions"));
        Ok(ended)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_names_are_trimmed_and_bounded() {
        assert_eq!(check_group("group", Some("  bosh-users ".into())).unwrap(), Some("bosh-users".into()));
        assert_eq!(check_group("group", Some("   ".into())).unwrap(), None);
        assert!(check_group("group", Some("x".repeat(GROUP_AT_MOST + 1))).is_err());
        assert!(check_group("group", Some("a\nb".into())).is_err());
    }
}
