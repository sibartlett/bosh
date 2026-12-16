//! A kind whose identity the request itself proves, with no trip to a
//! provider: Tailscale, whose `tailscaled` names the person at the device
//! a browser connects from (accounts.md#tailscale). The API asks it and
//! checks the request; what it hands here is a verified identity, and
//! everything after (linking, sessions that remember the link, refusals,
//! the audit trail) is the layer's, as for every kind.
//!
//! Such a kind is never an account's only way in, never confirms, makes
//! no accounts and reads no groups: its identity names a device, which can
//! be lost, shared or tagged later.

use uuid::Uuid;

use super::finish::{Finished, Refusal};
use super::{VerifiedIdentity, audit};
use crate::invitations::NewLink;
use crate::{Accounts, AccountsError, Clash, Device, SessionViewer, SignedIn, check_name, check_password};

/// Tailscale's kind, as its provider's row keeps it.
pub const TAILSCALE: &str = "tailscale";
/// Its provider's name, for the log and the links.
const TAILSCALE_NAME: &str = "Tailscale";

/// Tailscale's provider: there once the owner has turned it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectProvider {
    pub id: Uuid,
    pub enabled: bool,
    /// The tailnet it was turned on for, as Tailscale named it then.
    pub tailnet: Option<String>,
    /// How many accounts are linked through it.
    pub linked: i64,
}

/// The account an identity is linked to, for "Continue as".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedTo {
    pub account: Uuid,
    /// Its main profile, whose name and face the button shows.
    pub profile: Uuid,
    pub name: String,
}

impl Accounts {
    /// Tailscale's provider, if the owner has ever turned it on.
    pub async fn tailscale_provider(&self) -> Result<Option<DirectProvider>, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT p.id AS "id!: Uuid", p.enabled AS "enabled!: bool", p.settings,
                      (SELECT COUNT(*) FROM sign_in_links l WHERE l.provider_id = p.id) AS "linked!: i64"
               FROM sign_in_providers p WHERE p.kind = ?1 ORDER BY p.created, p.id LIMIT 1"#,
            TAILSCALE
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|r| DirectProvider {
            id: r.id,
            enabled: r.enabled,
            tailnet: serde_json::from_str::<serde_json::Value>(&r.settings)
                .ok()
                .and_then(|s| s.get("tailnet").and_then(|t| t.as_str()).map(str::to_owned)),
            linked: r.linked,
        }))
    }

    /// Turns signing in with Tailscale on or off: the owner's alone, with
    /// administration confirmed. Turned on the first time, its provider is
    /// made, for `tailnet` (what Tailscale names it, which the API read
    /// just now). Off keeps the links, and signs nobody in.
    pub async fn set_tailscale(
        &self,
        viewer: &SessionViewer,
        enabled: bool,
        tailnet: Option<&str>,
    ) -> Result<DirectProvider, AccountsError> {
        self.owner_only(viewer).await?;
        let settings = serde_json::json!({ "tailnet": tailnet }).to_string();
        let mut tx = self.inner.db.write().await?;
        let existing = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM sign_in_providers WHERE kind = ?1 ORDER BY created, id LIMIT 1"#,
            TAILSCALE
        )
        .fetch_optional(&mut *tx)
        .await?;
        let id = match existing {
            Some(id) => {
                sqlx::query!("UPDATE sign_in_providers SET enabled = ?2 WHERE id = ?1", id, enabled)
                    .execute(&mut *tx)
                    .await?;
                if tailnet.is_some() {
                    sqlx::query!("UPDATE sign_in_providers SET settings = ?2 WHERE id = ?1", id, settings)
                        .execute(&mut *tx)
                        .await?;
                }
                id
            }
            // Nothing to turn off.
            None if !enabled => {
                tx.commit().await?;
                return Err(AccountsError::NotFound);
            }
            None => {
                let (id, now) = (self.inner.context.new_id(), self.now());
                // Never automatic accounts, never a group: those columns
                // keep their defaults (nobody, none).
                sqlx::query!(
                    "INSERT INTO sign_in_providers (id, kind, name, enabled, settings, address, created)
                     VALUES (?1, ?2, ?3, 1, ?4, '', ?5)",
                    id,
                    TAILSCALE,
                    TAILSCALE_NAME,
                    settings,
                    now
                )
                .execute(&mut *tx)
                .await?;
                id
            }
        };
        tx.commit().await?;
        audit(id, None, if enabled { "Tailscale sign-in was turned on" } else { "Tailscale sign-in was turned off" });
        self.tailscale_provider().await?.ok_or(AccountsError::NotFound)
    }

    /// The direct kind's provider `provider`, if it's on: the only kind an
    /// identity may be handed to these for.
    async fn direct_provider(&self, provider: Uuid) -> Result<Option<super::providers::ProviderRow>, AccountsError> {
        Ok(self.provider_row(provider).await?.filter(|p| p.enabled && p.kind == TAILSCALE))
    }

    /// The account `subject` at the direct kind's `provider` is linked to,
    /// if it's on and the account isn't disabled: for "Continue as".
    pub async fn direct_linked_to(&self, provider: Uuid, subject: &str) -> Result<Option<LinkedTo>, AccountsError> {
        if self.direct_provider(provider).await?.is_none() {
            return Ok(None);
        }
        let row = sqlx::query!(
            r#"SELECT a.id AS "account!: Uuid", p.id AS "profile!: Uuid", p.name
               FROM sign_in_links l JOIN accounts a ON a.id = l.account_id
               JOIN profiles p ON p.account_id = a.id AND p.main = 1
               WHERE l.provider_id = ?1 AND l.subject = ?2 AND a.disabled = 0"#,
            provider,
            subject
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|r| LinkedTo { account: r.account, profile: r.profile, name: r.name }))
    }

    /// Signs in the identity the direct kind's `provider` verified: through
    /// its link, or refused (it makes no accounts). The session records
    /// the link, and isn't confirmed.
    pub async fn direct_sign_in(
        &self,
        provider: Uuid,
        identity: VerifiedIdentity,
        device: &Device,
    ) -> Result<Result<SignedIn, Refusal>, AccountsError> {
        let Some(row) = self.direct_provider(provider).await? else { return Ok(Err(Refusal::Off)) };
        match self.sign_in_through(&row, unconfirming(identity), device, "/".to_owned()).await? {
            Finished::SignedIn { signed_in, .. } => Ok(Ok(signed_in)),
            Finished::Refused { why, .. } => Ok(Err(why)),
            // Signing in ends one of those two ways.
            _ => Ok(Err(Refusal::Refused)),
        }
    }

    /// A refusal the API decided for the direct kind (a tagged device, a
    /// request through a proxy), written to the audit trail.
    pub fn direct_refused(&self, provider: Uuid, why: &str) {
        audit(provider, None, &format!("refused a sign-in: {why}"));
    }

    /// Links the session's account to the identity the direct kind's
    /// `provider` verified: from Account → Sign-in, its main profile's,
    /// after confirming it's them.
    pub async fn direct_link(
        &self,
        viewer: &SessionViewer,
        provider: Uuid,
        identity: VerifiedIdentity,
    ) -> Result<Result<(), Refusal>, AccountsError> {
        super::flows::own_account(viewer)?;
        if self.direct_provider(provider).await?.is_none() {
            return Ok(Err(Refusal::Off));
        }
        match self.link_identity(provider, viewer.account, &unconfirming(identity)).await? {
            Ok(()) => {
                audit(provider, Some(viewer.account), "linked from Account → Sign-in");
                Ok(Ok(()))
            }
            Err(why) => Ok(Err(why)),
        }
    }

    /// Accepts the invitation with `code`, as [`Accounts::accept_invitation`]
    /// does (a sign-in name and a password are still chosen: such a kind is
    /// never an account's only way in), and links the new account to the
    /// identity the direct kind's `provider` verified, in the same step.
    #[allow(clippy::too_many_arguments)]
    pub async fn accept_invitation_linked(
        &self,
        code: &str,
        name: &str,
        password: &str,
        profile_name: Option<&str>,
        device: &Device,
        provider: Uuid,
        identity: VerifiedIdentity,
    ) -> Result<SignedIn, AccountsError> {
        let waiting = self.waiting_invitation(code, device).await?;
        if self.direct_provider(provider).await?.is_none() {
            return Err(AccountsError::Conflict(Clash::ProviderOff));
        }
        let identity = unconfirming(identity);
        if self.linked_account(provider, &identity.subject).await?.is_some() {
            audit(provider, None, "refused an invitation: the identity is linked to another account");
            return Err(AccountsError::Conflict(Clash::LinkedElsewhere));
        }
        let name = check_name("name", name)?;
        check_name("profile_name", profile_name.unwrap_or(&name))?;
        check_password(password, &name)?;
        let hash = self.inner.passwords.hash(password, self.random()).await?;
        let link = NewLink { provider, identity: &identity };
        let signed_in = self.accept_waiting(&waiting, &name, Some(&hash), profile_name, device, Some(link)).await?;
        audit(provider, Some(signed_in.me.account), "an invitation was accepted, linking the device's user");
        Ok(signed_in)
    }
}

/// The identity as a direct kind's counts: it never confirms (no sign-in
/// time), and is never a second factor or in a group.
fn unconfirming(identity: VerifiedIdentity) -> VerifiedIdentity {
    VerifiedIdentity { auth_time: None, second_factor: false, groups: Vec::new(), sign_out_hint: None, ..identity }
}
