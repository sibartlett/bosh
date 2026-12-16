//! Starting a sign-in through a provider: its flow, kept server-side with
//! what it's for and bound to the browser that started it (and, for
//! linking and confirming, to the session), for 10 minutes and one use
//! (accounts.md#openid-connect). Flows, invitations waiting for their
//! sign-in name, and what a try read are kept in memory: a restart asks to
//! start again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use context::ms;
use uuid::Uuid;

use super::{Ask, FLOW_LASTS, FlowSecrets, Kind, KindProvider, ProviderState, VerifiedIdentity, redirect_address};
use crate::{Accounts, AccountsError, Clash, Device, Forbid, SessionViewer, hash_token, same};

/// The most flows waiting at once: past it, the oldest go first, so a
/// flood of starts holds bounded memory.
const FLOWS_AT_MOST: usize = 1000;

/// The identity layer's own state.
#[derive(Default)]
pub(crate) struct Sso {
    pub(super) kinds: Mutex<Vec<Arc<dyn Kind>>>,
    pub(super) sealer: OnceLock<seal::Sealer>,
    flows: Mutex<HashMap<Vec<u8>, Flow>>,
    joins: Mutex<HashMap<Vec<u8>, Join>>,
    tries: Mutex<HashMap<Uuid, (Tried, i64)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps `value` in `map` under `key`, with what expired dropped first and,
/// at [`FLOWS_AT_MOST`], the one expiring soonest.
fn keep<K: Eq + std::hash::Hash + Clone, V>(
    map: &mut HashMap<K, V>,
    key: K,
    value: V,
    now: i64,
    expires: impl Fn(&V) -> i64,
) {
    map.retain(|_, v| expires(v) > now);
    if map.len() >= FLOWS_AT_MOST
        && let Some(oldest) = map.iter().min_by_key(|(_, v)| expires(v)).map(|(k, _)| k.clone())
    {
        map.remove(&oldest);
    }
    map.insert(key, value);
}

/// What a flow is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    SignIn,
    /// Accepting the invitation, in place of choosing a password.
    Invitation(Uuid),
    Link {
        session: Uuid,
        account: Uuid,
    },
    Confirm {
        session: Uuid,
        account: Uuid,
    },
    /// The owner trying a sign-in: it links, makes and signs in nothing.
    Try {
        session: Uuid,
    },
}

impl Purpose {
    /// The session the flow belongs to, if it belongs to one.
    pub(super) fn session(self) -> Option<Uuid> {
        match self {
            Self::Link { session, .. } | Self::Confirm { session, .. } | Self::Try { session } => Some(session),
            Self::SignIn | Self::Invitation(_) => None,
        }
    }
}

pub(super) struct Flow {
    pub(super) provider: Uuid,
    pub(super) purpose: Purpose,
    pub(super) secrets: FlowSecrets,
    /// The hash of the browser's binding: its cookie.
    binding: Vec<u8>,
    pub(super) return_to: String,
    expires: i64,
}

/// What a sign-in starts as.
#[derive(Debug, Clone, Copy)]
pub enum Start<'a> {
    SignIn,
    /// Accepting an invitation by its code.
    Invitation {
        code: &'a str,
        device: &'a Device,
    },
    /// Linking the session's account, its identity confirmed.
    Link {
        viewer: &'a SessionViewer,
    },
    /// Confirming for administration, or that it's them.
    Confirm {
        viewer: &'a SessionViewer,
    },
    /// The owner trying a sign-in.
    Try {
        viewer: &'a SessionViewer,
    },
}

/// A started sign-in.
#[derive(Debug)]
pub struct Started {
    /// Where to send the browser: the provider's sign-in.
    pub address: String,
    /// The browser's binding, for its cookie: new for each start.
    pub binding: String,
}

/// An invitation accepted through a provider, waiting for its sign-in
/// name.
struct Join {
    provider: Uuid,
    invitation: Uuid,
    identity: VerifiedIdentity,
    expires: i64,
}

/// An invitation waiting for its sign-in name, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joining {
    pub provider: Uuid,
    pub provider_name: String,
    /// The provider's name for them, as a suggestion.
    pub suggested_name: Option<String>,
}

/// What a try read, and what it would mean here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tried {
    pub provider: Uuid,
    pub subject: String,
    pub name: Option<String>,
    pub groups: Vec<String>,
    pub second_factor: bool,
    /// The account it's linked to here, by name.
    pub linked_to: Option<String>,
    /// It's in the administrators' group.
    pub administrator: bool,
    /// A first sign-in would make it an account (automatic accounts).
    pub would_make_account: bool,
}

/// A return address as a flow keeps it: a path on this server, never
/// another site's.
fn return_path(asked: Option<&str>, default: &str) -> String {
    match asked {
        Some(path)
            if path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains(['\\', '\r', '\n', '#'])
                && path.len() <= 512 =>
        {
            path.to_owned()
        }
        _ => default.to_owned(),
    }
}

impl Accounts {
    fn hex<const N: usize>(&self) -> String {
        self.random::<N>().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Starts a sign-in through `provider`, for `start`: the address of the
    /// provider's sign-in, and the browser's new binding. `return_to` is
    /// where the browser lands after (a path here); `show_sign_in` asks the
    /// provider to show its sign-in rather than reuse its session.
    pub async fn sso_start(
        &self,
        provider: Uuid,
        start: Start<'_>,
        return_to: Option<&str>,
        show_sign_in: bool,
    ) -> Result<Started, AccountsError> {
        let found = self.provider_row(provider).await?.ok_or(AccountsError::NotFound)?;
        let purpose = match start {
            Start::SignIn => Purpose::SignIn,
            Start::Invitation { code, device } => Purpose::Invitation(self.waiting_invitation(code, device).await?.id),
            Start::Link { viewer } => {
                own_account(viewer)?;
                if self.link_of(provider, viewer.account).await?.is_some() {
                    return Err(AccountsError::Conflict(Clash::AlreadyLinked));
                }
                Purpose::Link { session: viewer.session, account: viewer.account }
            }
            Start::Confirm { viewer } => {
                if self.link_of(provider, viewer.account).await?.is_none() {
                    return Err(AccountsError::Conflict(Clash::NotLinked));
                }
                Purpose::Confirm { session: viewer.session, account: viewer.account }
            }
            Start::Try { viewer } => {
                self.owner_only(viewer).await?;
                Purpose::Try { session: viewer.session }
            }
        };
        // A try is how the owner checks a provider before turning it on.
        if !found.enabled && !matches!(purpose, Purpose::Try { .. }) {
            return Err(AccountsError::Conflict(Clash::ProviderOff));
        }
        let kind = self.kind(&found.kind).ok_or(AccountsError::Conflict(Clash::ProviderOff))?;
        let secret = self.open_secret(&found)?;
        let secrets = FlowSecrets { state: self.hex::<32>(), nonce: self.hex::<32>(), verifier: self.hex::<32>() };
        let binding = self.hex::<32>();
        let redirect = redirect_address(&found.address);
        let ask = Ask { fresh: matches!(purpose, Purpose::Confirm { .. }), show_sign_in };
        let started = kind
            .start(
                KindProvider {
                    id: found.id,
                    settings: &found.settings,
                    secret: secret.as_deref().map(String::as_str),
                    redirect: &redirect,
                },
                &secrets,
                ask,
            )
            .await;
        let address = match started {
            Ok(address) => address,
            Err(err) => {
                self.provider_answered(&found, ProviderState::of(&err)).await;
                return Err(AccountsError::Provider(err));
            }
        };
        let default = match purpose {
            Purpose::Try { .. } => "/settings/users/sign-in",
            Purpose::Link { .. } => "/account/sign-in",
            _ => "/",
        };
        let now = self.now();
        let flow = Flow {
            provider: found.id,
            purpose,
            binding: hash_token(&binding),
            return_to: return_path(return_to, default),
            expires: now + ms(FLOW_LASTS),
            secrets: secrets.clone(),
        };
        keep(&mut lock(&self.sso().flows), hash_token(&secrets.state), flow, now, |f| f.expires);
        Ok(Started { address, binding })
    }

    /// Takes the flow `state` names, once: none when there's none, it
    /// expired, or `binding` (the browser's) isn't the one that started it.
    pub(super) fn take_flow(&self, state: &str, binding: Option<&str>) -> Result<Flow, Option<Box<Flow>>> {
        let now = self.now();
        let flow = lock(&self.sso().flows).remove(&hash_token(state));
        let Some(flow) = flow.filter(|f| f.expires > now) else { return Err(None) };
        match binding {
            Some(binding) if same(&hash_token(binding), &flow.binding) => Ok(flow),
            // Another browser's: refused, and not usable again.
            _ => Err(Some(Box::new(flow))),
        }
    }

    pub(super) fn keep_join(&self, binding: &str, provider: Uuid, invitation: Uuid, identity: VerifiedIdentity) {
        let now = self.now();
        let join = Join { provider, invitation, identity, expires: now + ms(FLOW_LASTS) };
        keep(&mut lock(&self.sso().joins), hash_token(binding), join, now, |j| j.expires);
    }

    /// The invitation the browser with `binding` accepted through a
    /// provider, waiting for its sign-in name.
    pub async fn sso_joining(&self, binding: &str) -> Result<Option<Joining>, AccountsError> {
        let now = self.now();
        let found = lock(&self.sso().joins)
            .get(&hash_token(binding))
            .filter(|j| j.expires > now)
            .map(|j| (j.provider, j.identity.name.clone()));
        let Some((provider, suggested_name)) = found else { return Ok(None) };
        let Some(row) = self.provider_row(provider).await? else { return Ok(None) };
        Ok(Some(Joining { provider, provider_name: row.name, suggested_name }))
    }

    /// Takes what [`Accounts::sso_joining`] shows, once.
    pub(super) fn take_join(&self, binding: &str) -> Option<(Uuid, Uuid, VerifiedIdentity)> {
        let now = self.now();
        let join = lock(&self.sso().joins).remove(&hash_token(binding))?;
        (join.expires > now).then_some((join.provider, join.invitation, join.identity))
    }

    pub(super) fn keep_try(&self, session: Uuid, tried: Tried) {
        let now = self.now();
        keep(&mut lock(&self.sso().tries), session, (tried, now + ms(FLOW_LASTS)), now, |(_, expires)| *expires);
    }

    /// What the owner's last try in this session read, once.
    pub fn sso_tried(&self, viewer: &SessionViewer) -> Option<Tried> {
        let now = self.now();
        lock(&self.sso().tries).remove(&viewer.session).filter(|(_, expires)| *expires > now).map(|(t, _)| t)
    }
}

/// Linking and Account → Sign-in are the account's main profile's.
pub(super) fn own_account(viewer: &SessionViewer) -> Result<(), AccountsError> {
    if !viewer.main {
        return Err(AccountsError::Forbidden(Forbid::MainProfileOnly));
    }
    // Linking after confirming it's them: the password, or the provider
    // again, recently.
    if !viewer.confirmed {
        return Err(AccountsError::ConfirmationRequired);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_return_address_is_a_path_here() {
        assert_eq!(return_path(Some("/account/sign-in"), "/"), "/account/sign-in");
        assert_eq!(return_path(Some("//evil.example/x"), "/"), "/");
        assert_eq!(return_path(Some("https://evil.example"), "/"), "/");
        assert_eq!(return_path(Some("/\\evil.example"), "/"), "/");
        assert_eq!(return_path(Some("/a\r\nSet-Cookie: x"), "/"), "/");
        assert_eq!(return_path(None, "/settings"), "/settings");
    }
}
