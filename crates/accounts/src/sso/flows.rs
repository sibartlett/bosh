//! Starting a sign-in through a provider: its flow, kept server-side with
//! what it's for and bound to the browser that started it (and, for
//! linking and confirming, to the session), for 10 minutes and one use
//! (accounts.md#openid-connect). Flows, invitations waiting for their
//! sign-in name, and what a try read are kept in memory: a restart asks to
//! start again.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use context::ms;
use uuid::Uuid;

use super::configured::InUse;
use super::providers::ProviderRow;
use super::{
    Ask, FLOW_LASTS, FlowSecrets, Kind, KindError, KindProvider, ProviderState, VerifiedIdentity, redirect_address,
};
use crate::limits::{address_key, fairest_to_drop};
use crate::{Accounts, AccountsError, Clash, Device, Forbid, SessionViewer, hash_token, same};

/// The most flows waiting at once: past it, the oldest go first, so a
/// flood of starts holds bounded memory.
const FLOWS_AT_MOST: usize = 1000;
/// Sign-ins and invitations an address may start in [`STARTS_WINDOW`].
pub(crate) const STARTS_FROM_AN_ADDRESS: usize = 30;
/// Starts everyone the server can't tell apart shares in [`STARTS_WINDOW`]:
/// below [`FLOWS_AT_MOST`], so they can't push out every flow waiting.
pub(crate) const STARTS_SHARED: usize = 300;
pub(crate) const STARTS_WINDOW: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The identity layer's own state.
#[derive(Default)]
pub(crate) struct Sso {
    pub(super) kinds: Mutex<Vec<Arc<dyn Kind>>>,
    pub(super) sealer: OnceLock<seal::Sealer>,
    pub(super) hint_sealer: OnceLock<seal::Sealer>,
    flows: Mutex<HashMap<Vec<u8>, Flow>>,
    joins: Mutex<HashMap<Vec<u8>, Join>>,
    tries: Mutex<HashMap<Uuid, (Tried, i64)>>,
    /// The provider the environment sets.
    pub(super) configured: Mutex<Option<InUse>>,
    /// Bosh's address, for that one.
    pub(super) address: Mutex<Option<String>>,
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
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

/// Keeps `flow` under `key`, as [`keep`] does, but at [`FLOWS_AT_MOST`]
/// the flow that goes is the one [`fairest_to_drop`] chooses by where
/// each started from, so a flood pushes out its own flows first.
fn keep_flow(flows: &mut HashMap<Vec<u8>, Flow>, key: Vec<u8>, flow: Flow, now: i64) {
    flows.retain(|_, f| f.expires > now);
    if flows.len() >= FLOWS_AT_MOST
        && let Some(oldest) = fairest_to_drop(flows.iter(), |f| f.from, |f| f.expires)
    {
        flows.remove(&oldest);
    }
    flows.insert(key, flow);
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
        email: bool,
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
    /// The provider's saved address is HTTPS: the binding is then only
    /// ever the `__Host-` cookie's, which no other site can set.
    pub(super) https: bool,
    expires: i64,
    /// Where a start nobody signed in for came from, as its limit counts it
    /// ([`address_key`]).
    from: Option<IpAddr>,
}

/// The browser's flow bindings, from its cookies: the `__Host-` one, set
/// for a saved address on HTTPS, and the plain one. A flow takes the one
/// its address calls for, so a plain cookie planted by another site on
/// the same domain (or over plain HTTP) never stands in for the other.
#[derive(Debug, Clone, Copy, Default)]
pub struct Binding<'a> {
    pub secure: Option<&'a str>,
    pub plain: Option<&'a str>,
}

impl<'a> Binding<'a> {
    /// The binding for a flow at an address on HTTPS, or not.
    pub fn for_https(self, https: bool) -> Option<&'a str> {
        if https { self.secure } else { self.plain }
    }
}

/// What a sign-in starts as.
#[derive(Debug, Clone, Copy)]
pub enum Start<'a> {
    SignIn {
        device: &'a Device,
    },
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
    /// Confirming one email change, independently of administration.
    Email {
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
    /// As its flow's: which of the browser's bindings it's kept by.
    https: bool,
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

/// The join the browser's bindings name: by the `__Host-` cookie when it
/// was kept for an address on HTTPS, by the plain one when not.
fn join_of<'m>(joins: &'m HashMap<Vec<u8>, Join>, binding: Binding<'_>) -> Option<&'m Join> {
    [(binding.secure, true), (binding.plain, false)]
        .into_iter()
        .filter_map(|(b, https)| Some((joins.get(&hash_token(b?))?, https)))
        .find(|(join, https)| join.https == *https)
        .map(|(join, _)| join)
}

/// A return address as a flow keeps it: a path on this server, never
/// another site's.
fn return_path(asked: Option<&str>, default: &str) -> String {
    match asked {
        Some(path)
            if path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains(['\\', '#'])
                && path.is_ascii()
                && !path.chars().any(char::is_control)
                && path.len() <= 512 =>
        {
            path.to_owned()
        }
        _ => default.to_owned(),
    }
}

impl Accounts {
    /// `N` random bytes, as hex.
    pub(crate) fn hex<const N: usize>(&self) -> String {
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
        let mut found = self.provider_row(provider).await?.ok_or(AccountsError::NotFound)?;
        // Starts nobody signed in for are limited by address, so a flood
        // from one can't push everyone's waiting flows out; one the server
        // can't tell apart shares a limit with everyone else's, below the
        // bound on flows. Only a start that asked the provider stays
        // counted.
        let at = self.elapsed();
        let (from, counted) = match start {
            Start::SignIn { device } | Start::Invitation { device, .. } => {
                let from = address_key(device.address);
                let counted = self.count_attempt(
                    |attempts| attempts.sso_starts.wait(from, at),
                    |attempts| attempts.sso_starts.count(from, at),
                    move |attempts| attempts.sso_starts.uncount(from, at),
                )?;
                (from, Some(counted))
            }
            _ => (None, None),
        };
        let purpose = match start {
            Start::SignIn { .. } => Purpose::SignIn,
            Start::Invitation { code, device } => Purpose::Invitation(self.waiting_invitation(code, device).await?.id),
            Start::Link { viewer } => {
                own_account(viewer)?;
                if self.link_of(provider, viewer.account).await?.is_some() {
                    return Err(AccountsError::Conflict(Clash::AlreadyLinked));
                }
                Purpose::Link { session: viewer.session, account: viewer.account }
            }
            Start::Confirm { viewer } | Start::Email { viewer } => {
                let email = matches!(start, Start::Email { .. });
                if email {
                    crate::two_step::main_profile(viewer)?;
                }
                if self.link_of(provider, viewer.account).await?.is_none() {
                    return Err(AccountsError::Conflict(Clash::NotLinked));
                }
                Purpose::Confirm { email, session: viewer.session, account: viewer.account }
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
        // The environment set it, and Bosh has no address to come back to yet.
        if found.address.is_empty() {
            return Err(AccountsError::Conflict(Clash::ProviderOff));
        }
        let secrets = FlowSecrets { state: self.hex::<32>(), nonce: self.hex::<32>(), verifier: self.hex::<32>() };
        let binding = self.hex::<32>();
        let ask = Ask { fresh: matches!(purpose, Purpose::Confirm { .. }), show_sign_in };
        let mut started = self.ask_to_start(&found, &secrets, ask).await?;
        // The environment's issuer may not have been checked yet, as it is
        // when Settings saves one.
        if found.configured.is_some()
            && matches!(started, Err(KindError::WrongIssuer))
            && self.ask_provider(&found).await.is_ok()
        {
            found = self.provider_row(provider).await?.ok_or(AccountsError::NotFound)?;
            started = self.ask_to_start(&found, &secrets, ask).await?;
        }
        // The provider was asked: counted, whatever it answered.
        if let Some(counted) = counted {
            counted.keep();
        }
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
            Purpose::Confirm { email: true, .. } => "/account/email",
            _ => "/",
        };
        let now = self.now();
        let flow = Flow {
            provider: found.id,
            purpose,
            binding: hash_token(&binding),
            return_to: return_path(return_to, default),
            https: found.address.starts_with("https://"),
            expires: now + ms(FLOW_LASTS),
            secrets: secrets.clone(),
            from,
        };
        keep_flow(&mut lock(&self.sso().flows), hash_token(&secrets.state), flow, now);
        Ok(Started { address, binding })
    }

    /// The address of `provider`'s sign-in, asked of its kind.
    async fn ask_to_start(
        &self,
        provider: &ProviderRow,
        secrets: &FlowSecrets,
        ask: Ask,
    ) -> Result<Result<String, KindError>, AccountsError> {
        let kind = self.kind(&provider.kind).ok_or(AccountsError::Conflict(Clash::ProviderOff))?;
        let secret = self.open_secret(provider)?;
        let provider = KindProvider {
            id: provider.id,
            settings: &provider.settings,
            secret: secret.as_deref().map(String::as_str),
            redirect: &redirect_address(&provider.address),
        };
        Ok(kind.start(provider, secrets, ask).await)
    }

    /// Takes the flow `state` names, once: none when there's none, it
    /// expired, or `binding` (the browser's) isn't the one that started it.
    pub(super) fn take_flow(&self, state: &str, binding: Binding<'_>) -> Result<Flow, Option<Box<Flow>>> {
        let now = self.now();
        let flow = lock(&self.sso().flows).remove(&hash_token(state));
        let Some(flow) = flow.filter(|f| f.expires > now) else { return Err(None) };
        match binding.for_https(flow.https) {
            Some(binding) if same(&hash_token(binding), &flow.binding) => Ok(flow),
            // Another browser's: refused, and not usable again.
            _ => Err(Some(Box::new(flow))),
        }
    }

    pub(super) fn keep_join(
        &self,
        binding: &str,
        https: bool,
        provider: Uuid,
        invitation: Uuid,
        identity: VerifiedIdentity,
    ) {
        let now = self.now();
        let join = Join { provider, invitation, identity, https, expires: now + ms(FLOW_LASTS) };
        keep(&mut lock(&self.sso().joins), hash_token(binding), join, now, |j| j.expires);
    }

    /// The invitation the browser with `binding` accepted through a
    /// provider, waiting for its sign-in name.
    pub async fn sso_joining(&self, binding: Binding<'_>) -> Result<Option<Joining>, AccountsError> {
        let now = self.now();
        let found = {
            let joins = lock(&self.sso().joins);
            join_of(&joins, binding).filter(|j| j.expires > now).map(|j| (j.provider, j.identity.name.clone()))
        };
        let Some((provider, suggested_name)) = found else { return Ok(None) };
        let Some(row) = self.provider_row(provider).await? else { return Ok(None) };
        Ok(Some(Joining { provider, provider_name: row.name, suggested_name }))
    }

    /// Takes what [`Accounts::sso_joining`] shows, once: with the binding
    /// it was kept by, and whether that's the `__Host-` cookie's.
    pub(super) fn take_join(&self, binding: Binding<'_>) -> Option<(String, bool, Uuid, Uuid, VerifiedIdentity)> {
        let now = self.now();
        let mut joins = lock(&self.sso().joins);
        let https = join_of(&joins, binding)?.https;
        let key = binding.for_https(https)?;
        let join = joins.remove(&hash_token(key))?;
        (join.expires > now).then(|| (key.to_owned(), https, join.provider, join.invitation, join.identity))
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
        // It goes back in a `Location`, which takes ASCII alone.
        assert_eq!(return_path(Some("/caf\u{e9}"), "/"), "/");
    }

    fn flow(from: &str, expires: i64) -> Flow {
        Flow {
            provider: Uuid::nil(),
            purpose: Purpose::SignIn,
            secrets: FlowSecrets { state: String::new(), nonce: String::new(), verifier: String::new() },
            binding: Vec::new(),
            return_to: "/".into(),
            https: true,
            expires,
            from: Some(from.parse().unwrap()),
        }
    }

    #[test]
    fn a_full_table_pushes_out_the_flows_of_where_most_came_from() {
        let mut flows = HashMap::new();
        // Someone's, expiring soonest, and a flood's from two addresses.
        keep_flow(&mut flows, b"someone".to_vec(), flow("192.0.2.1", 10), 0);
        for n in 0..FLOWS_AT_MOST - 1 {
            let from = if n % 3 == 0 { "2001:db8:1::" } else { "2001:db8:2::" };
            keep_flow(&mut flows, n.to_be_bytes().to_vec(), flow(from, 20 + i64::try_from(n).unwrap()), 0);
        }
        keep_flow(&mut flows, b"more".to_vec(), flow("2001:db8:1::", 5000), 0);
        assert_eq!(flows.len(), FLOWS_AT_MOST);
        assert!(flows.contains_key(b"someone".as_slice()), "the flood's own went first");
        assert!(!flows.contains_key(1usize.to_be_bytes().as_slice()), "the soonest of the most: {}", flows.len());
    }
}
