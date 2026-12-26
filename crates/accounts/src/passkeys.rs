//! Passkeys ([accounts.md](../../../specs/accounts.md#passkeys)): signing in
//! with one by itself, which counts as both steps; one as the second step
//! after a password; and one confirming it's the person, for administration
//! and the account's own changes.
//!
//! - **Kept**: webauthn-rs's record of each (its public key, its counter
//!   and its flags), the name it was made at, its own name, when it was
//!   added and last used; at most 10 an account. Nothing kept signs in by
//!   itself.
//! - **Where they work**: one address the owner chooses (the away address
//!   by default, once there is one), HTTPS at a domain name or
//!   `http://localhost`, as browsers allow. A passkey works only at the
//!   name it was made at: choosing another stops those made at the old one.
//! - **Ceremonies**: each challenge waits in memory for its answer, at most
//!   5 minutes, and is taken once, answered or not. webauthn-rs makes the
//!   challenges itself, from the system's random numbers, as a challenge
//!   needs; nothing here reads the time but through the context.
//! - **Counters**: an answer whose counter didn't go up, from a passkey
//!   that counts, may be from a copy of it, and is refused.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use context::ms;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;
use webauthn_rs::prelude::{
    CredentialID, DiscoverableAuthentication, Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Url, Webauthn, WebauthnBuilder, WebauthnError,
};

use crate::limits::{address_key, fairest_to_drop};
use crate::two_step::{Tx, main_profile, needed};
use crate::{Accounts, AccountsError, Clash, Device, SessionViewer, check_name, hash_token};

/// The most passkeys an account has.
pub const PASSKEYS_AT_MOST: i64 = 10;
/// How long a challenge waits for its answer: as long as browsers show
/// their window by default.
const CEREMONY_LASTS: Duration = Duration::from_secs(5 * 60);
/// Challenges waiting of each kind, at most: a bound on memory, as anyone
/// can ask for one to sign in with. Those anyone asks for are counted
/// apart, so asking for many can't push out a second step's or a
/// confirmation's.
const CEREMONIES_AT_MOST: usize = 1000;

/// Bytes of a passkey sign-in's id, given to the page.
const SIGN_IN_ID_LEN: usize = 32;

/// Where passkeys belong: the address they're made and used at, and its
/// name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// `https://bosh.example.com`, or `http://localhost:2674`: an origin,
    /// with no path.
    pub address: String,
    /// Its host: the WebAuthn relying party's id, which passkeys are bound
    /// to.
    pub name: String,
}

impl Place {
    /// The place `address` names, if passkeys can work there: HTTPS at a
    /// domain name (not an IP address), or `localhost`, which browsers
    /// treat as secure over plain HTTP too.
    pub fn parse(address: &str) -> Option<Self> {
        let url = Url::parse(address.trim()).ok()?;
        // A name ending in a dot is another origin than its relying party's
        // name: refused.
        let host = url.domain().filter(|d| !d.ends_with('.'))?.to_ascii_lowercase();
        let secure = match url.scheme() {
            "https" => host.contains('.') || host == "localhost",
            "http" => host == "localhost",
            _ => false,
        };
        let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
        let plain = url.username().is_empty() && url.password().is_none();
        (secure && bare && plain).then(|| Self { address: url.origin().ascii_serialization(), name: host })
    }
}

/// Why a passkey isn't taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasskeyRefused {
    /// No challenge waits for it: none asked, it expired, it was answered
    /// already, or where passkeys belong changed meanwhile. Ask again.
    Gone,
    /// It's no passkey here: none of an account's (of this account's, for
    /// one asked of it), or one made at a name passkeys no longer belong
    /// to.
    Unknown,
    /// It didn't check: another site's, signed wrongly, its person not
    /// verified, or its counter not gone up (it may be a copy).
    Failed,
}

/// An account's passkey, as Account → Sign-in lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyView {
    pub id: Uuid,
    /// The browser's own id of it, as the browser writes it (base64url).
    pub credential: String,
    pub name: String,
    pub added: i64,
    pub last_used: Option<i64>,
    /// The name it was made at.
    pub made_at: String,
    /// It's made at the name passkeys belong to now, so it signs in.
    pub works: bool,
    /// It signed in the session asking.
    pub here: bool,
}

/// An account's passkeys, and where they work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnPasskeys {
    pub passkeys: Vec<PasskeyView>,
    /// Where passkeys belong; none until one is chosen.
    pub place: Option<Place>,
}

/// A passkey added: it, and the recovery codes made where adding it turned
/// two-step sign-in on (setting it up because the server requires it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyAdded {
    pub passkey: PasskeyView,
    pub recovery_codes: Option<Vec<String>>,
}

/// A challenge for signing in with a passkey by itself: its id, given back
/// with the answer, and the options for the browser.
#[derive(Debug, Clone)]
pub struct SignInChallenge {
    pub id: String,
    pub options: Value,
}

/// A second step, or confirming it's the person: a code, or a passkey
/// answering the challenge given to `session`.
#[derive(Debug, Clone, Copy)]
pub enum Given<'a> {
    Code(&'a str),
    Passkey { session: Uuid, credential: &'a Value },
}

/// The challenges waiting, by what they're for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// Signing in with a passkey by itself, by its id's hash.
    SignIn(Vec<u8>),
    /// The second step of the sign-in waiting with this ticket's hash.
    Ticket(Vec<u8>),
    /// Confirming it's the person, in this session.
    Session(Uuid),
}

enum Ceremony {
    /// Any account's passkey, the person choosing it.
    Anyone(DiscoverableAuthentication),
    /// One of this account's.
    Account(Uuid, PasskeyAuthentication),
}

struct Pending {
    ceremony: Ceremony,
    /// Where passkeys belonged when it was asked: answered only there.
    address: String,
    since: i64,
    /// Where a sign-in challenge was asked from ([`address_key`]), for
    /// which goes when the table is full.
    from: Option<IpAddr>,
}

/// A passkey being added.
struct Registering {
    state: PasskeyRegistration,
    /// The session that asked: only it finishes it.
    session: Uuid,
    address: String,
    since: i64,
}

/// What waits in memory for passkeys.
#[derive(Default)]
pub(crate) struct Ceremonies {
    pending: Mutex<HashMap<Key, Pending>>,
    /// By account.
    registering: Mutex<HashMap<Uuid, Registering>>,
}

impl Ceremonies {
    fn pending(&self) -> MutexGuard<'_, HashMap<Key, Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn registering(&self) -> MutexGuard<'_, HashMap<Uuid, Registering>> {
        self.registering.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A passkey's answer that checked, not written yet: what's written of it.
pub(crate) struct Used {
    pub(crate) id: Uuid,
    pub(crate) account: Uuid,
    /// Its record, its counter moved on.
    credential: String,
}

/// Why passkeys are to follow Bosh's address.
#[derive(Debug, Clone, Copy)]
pub enum Follow<'a> {
    /// The owner saved another in Settings, in place of the one `before`:
    /// it asked about the passkeys there, which may stop working.
    Saved { by: Uuid, before: Option<&'a str> },
    /// The server started, perhaps with another address in its environment,
    /// and nobody to ask.
    Started,
}

/// Puts passkeys at `address`, for [`Accounts::move_passkeys`].
async fn put_passkeys(tx: &mut Tx, address: &str, boshs: Option<&str>) -> Result<(), AccountsError> {
    let place = Place::parse(address)
        .ok_or(AccountsError::Invalid { field: "passkeys_address", why: crate::Refused::PasskeysAddress })?;
    let own = boshs.is_some_and(|boshs| boshs != place.address);
    sqlx::query!(
        "UPDATE sign_in_settings SET passkeys_address = ?1, passkeys_rp_id = ?2, passkeys_own_address = ?3 WHERE id = 1",
        place.address,
        place.name,
        own
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

impl Accounts {
    fn ceremonies(&self) -> &Ceremonies {
        &self.inner.passkeys
    }

    /// Where passkeys belong, if anywhere yet.
    pub async fn passkeys_place(&self) -> Result<Option<Place>, AccountsError> {
        let row = sqlx::query!("SELECT passkeys_address, passkeys_rp_id FROM sign_in_settings WHERE id = 1")
            .fetch_one(self.inner.db.read())
            .await?;
        Ok(row.passkeys_address.zip(row.passkeys_rp_id).map(|(address, name)| Place { address, name }))
    }

    async fn place_needed(&self) -> Result<Place, AccountsError> {
        self.passkeys_place().await?.ok_or(AccountsError::Conflict(Clash::NoPasskeysPlace))
    }

    /// The relying party for `place`, named after the server.
    async fn relying_party(&self, place: &Place) -> Result<Webauthn, AccountsError> {
        let origin = Url::parse(&place.address).map_err(|_| AccountsError::Conflict(Clash::NoPasskeysPlace))?;
        let name = self.shown_server_name().await?;
        WebauthnBuilder::new(&place.name, &origin)
            .map(|builder| builder.rp_name(&name).timeout(CEREMONY_LASTS))
            .and_then(WebauthnBuilder::build)
            .map_err(|err| {
                tracing::warn!(error = %err, "passkeys' address can't be used");
                AccountsError::Conflict(Clash::NoPasskeysPlace)
            })
    }

    /// Keeps `ceremony` waiting for its answer, by `key`; past the most of
    /// its kind, one of that kind goes, as [`fairest_to_drop`] chooses by
    /// where each was asked from (`from`: sign-in challenges'), so a flood
    /// pushes out its own first.
    fn hold(&self, key: Key, ceremony: Ceremony, place: &Place, from: Option<IpAddr>) {
        let now = self.now();
        let mut pending = self.ceremonies().pending();
        pending.retain(|_, p| now - p.since < ms(CEREMONY_LASTS));
        let anyones = |k: &Key| matches!(k, Key::SignIn(_));
        let kind = anyones(&key);
        let same = pending.keys().filter(|k| anyones(k) == kind).count();
        if same >= CEREMONIES_AT_MOST
            && !pending.contains_key(&key)
            && let Some(oldest) =
                fairest_to_drop(pending.iter().filter(|(k, _)| anyones(k) == kind), |p| p.from, |p| p.since)
        {
            pending.remove(&oldest);
        }
        pending.insert(key, Pending { ceremony, address: place.address.clone(), since: now, from });
    }

    /// Takes the challenge waiting by `key` out, once, if it's still good
    /// and passkeys still belong where it was asked.
    fn take_ceremony(&self, key: &Key, place: &Place) -> Result<Ceremony, AccountsError> {
        let now = self.now();
        let pending = self.ceremonies().pending().remove(key);
        match pending {
            Some(p) if now - p.since < ms(CEREMONY_LASTS) && p.address == place.address => Ok(p.ceremony),
            _ => Err(AccountsError::PasskeyRefused(PasskeyRefused::Gone)),
        }
    }

    /// Forgets the challenge waiting for the sign-in with `ticket_hash`.
    pub(crate) fn forget_ticket_ceremony(&self, ticket_hash: &[u8]) {
        self.ceremonies().pending().remove(&Key::Ticket(ticket_hash.to_vec()));
    }

    /// `account`'s passkeys that work, as webauthn-rs reads them.
    async fn working_passkeys(&self, account: Uuid) -> Result<Vec<Passkey>, AccountsError> {
        let rows = sqlx::query_scalar!("SELECT credential FROM working_passkeys WHERE account_id = ?1", account)
            .fetch_all(self.inner.db.read())
            .await?;
        Ok(rows.iter().filter_map(|json| serde_json::from_str(json).ok()).collect())
    }

    /// A challenge for one of `account`'s passkeys, waiting by `key`: the
    /// options for the browser.
    pub(crate) async fn passkey_challenge(&self, account: Uuid, key: Key) -> Result<Value, AccountsError> {
        let place = self.place_needed().await?;
        let passkeys = self.working_passkeys(account).await?;
        if passkeys.is_empty() {
            return Err(AccountsError::Conflict(Clash::NoPasskeys));
        }
        let (options, state) =
            self.relying_party(&place).await?.start_passkey_authentication(&passkeys).map_err(|err| {
                tracing::warn!(error = %err, "a passkey's challenge couldn't be made");
                AccountsError::PasskeyRefused(PasskeyRefused::Failed)
            })?;
        self.hold(key, Ceremony::Account(account, state), &place, None);
        Ok(serde_json::to_value(options).unwrap_or_default())
    }

    /// Checks a passkey's answer to the challenge waiting by `key`: one of
    /// `account`'s, where it's for one, that works, signed rightly with a
    /// counter gone up. Nothing is written: [`write_use`] does.
    pub(crate) async fn passkey_answer(
        &self,
        key: &Key,
        account: Option<Uuid>,
        credential: &Value,
    ) -> Result<Used, AccountsError> {
        let place = self.place_needed().await?;
        let ceremony = self.take_ceremony(key, &place)?;
        let answer = PublicKeyCredential::deserialize(credential)
            .map_err(|_| AccountsError::PasskeyRefused(PasskeyRefused::Failed))?;
        let cred_id = answer.get_credential_id().to_vec();
        let row = sqlx::query!(
            r#"SELECT id AS "id: Uuid", account_id AS "account: Uuid", credential
               FROM working_passkeys WHERE credential_id = ?1"#,
            cred_id
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        let Some(row) = row.filter(|r| account.is_none_or(|a| a == r.account)) else {
            return Err(AccountsError::PasskeyRefused(PasskeyRefused::Unknown));
        };
        let mut passkey: Passkey = serde_json::from_str(&row.credential).map_err(|err| {
            tracing::error!(error = %err, passkey = %row.id, "a passkey's record can't be read");
            AccountsError::PasskeyRefused(PasskeyRefused::Unknown)
        })?;
        let party = self.relying_party(&place).await?;
        let checked = match ceremony {
            Ceremony::Anyone(state) => {
                // The account the browser says it's for is the one whose
                // passkey it is.
                let (user, _) = party
                    .identify_discoverable_authentication(&answer)
                    .map_err(|_| AccountsError::PasskeyRefused(PasskeyRefused::Failed))?;
                if user != row.account {
                    return Err(AccountsError::PasskeyRefused(PasskeyRefused::Failed));
                }
                party.finish_discoverable_authentication_v2(&answer, state, &passkey)
            }
            Ceremony::Account(asked_of, state) => {
                if asked_of != row.account {
                    return Err(AccountsError::PasskeyRefused(PasskeyRefused::Unknown));
                }
                party.finish_passkey_authentication(&answer, &state)
            }
        };
        let result = checked.map_err(|err| {
            if matches!(err, WebauthnError::CredentialPossibleCompromise) {
                tracing::warn!(passkey = %row.id, account = %row.account, "a passkey's counter didn't go up: it may be a copy");
            } else {
                tracing::info!(error = %err, account = %row.account, "a passkey's answer didn't check");
            }
            AccountsError::PasskeyRefused(PasskeyRefused::Failed)
        })?;
        passkey.update_credential(&result);
        let credential = serde_json::to_string(&passkey).unwrap_or(row.credential);
        Ok(Used { id: row.id, account: row.account, credential })
    }

    // Signing in with one ----------------------------------------------------

    /// A challenge for signing in with a passkey by itself: from the
    /// button, or offered as the name field is focused.
    /// Asking isn't limited; `device` is where it was asked from.
    pub async fn begin_passkey_sign_in(&self, device: &Device) -> Result<SignInChallenge, AccountsError> {
        let place = self.place_needed().await?;
        // Not limited: a limit by address would let anyone sharing one (a
        // proxy not named) keep everyone else's passkeys out. A flood
        // pushes out its own first instead ([`fairest_to_drop`]).
        let from = address_key(device.address);
        let (options, state) =
            self.relying_party(&place).await?.start_discoverable_authentication().map_err(|err| {
                tracing::warn!(error = %err, "a passkey's challenge couldn't be made");
                AccountsError::PasskeyRefused(PasskeyRefused::Failed)
            })?;
        let id = self.hex::<SIGN_IN_ID_LEN>();
        self.hold(Key::SignIn(hash_token(&id)), Ceremony::Anyone(state), &place, from);
        Ok(SignInChallenge { id, options: serde_json::to_value(options).unwrap_or_default() })
    }

    /// Signs in with a passkey's answer to the challenge `id`: as its
    /// account's main profile, both steps taken, which counts as
    /// confirming. Passkeys sign in whether or not password sign-in is on.
    pub async fn passkey_sign_in(
        &self,
        id: &str,
        credential: &Value,
        device: &Device,
    ) -> Result<crate::SignedIn, AccountsError> {
        let used = self.passkey_answer(&Key::SignIn(hash_token(id)), None, credential).await?;
        let account = used.account;
        let profile = sqlx::query_scalar!(
            r#"SELECT p.id AS "id: Uuid" FROM profiles p JOIN accounts a ON a.id = p.account_id
               WHERE p.account_id = ?1 AND p.main = 1 AND a.disabled = 0"#,
            account
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::PasskeyRefused(PasskeyRefused::Unknown))?;
        let mut tx = self.inner.db.write().await?;
        let start = crate::sso::SessionStart::password(self.now());
        let token = self.insert_session_as(&mut tx, account, profile, device, start).await?;
        write_use(&mut tx, &used, Some(&token), self.now()).await?;
        tx.commit().await?;
        tracing::info!(account = %account, "signed in with a passkey");
        let me = self.me(account, profile).await?.ok_or(AccountsError::NotFound)?;
        Ok(crate::SignedIn { token, me })
    }

    /// A challenge for the sign-in waiting with `ticket`, for its second
    /// step: one of its account's passkeys.
    pub async fn begin_second_step_passkey(&self, ticket: &str) -> Result<Value, AccountsError> {
        let hash = crate::session_hash(ticket).ok_or(AccountsError::SecondStepGone)?;
        let account = self.waiting_account(ticket).ok_or(AccountsError::SecondStepGone)?;
        self.passkey_challenge(account, Key::Ticket(hash)).await
    }

    /// A challenge for confirming it's the person in `viewer`'s session,
    /// with one of the account's passkeys: confirming for administration,
    /// the account's own changes, and turning two-step on with passkeys.
    pub async fn begin_own_passkey(&self, viewer: &SessionViewer) -> Result<Value, AccountsError> {
        self.passkey_challenge(viewer.account, Key::Session(viewer.session)).await
    }

    /// Checks a passkey given in `viewer`'s session, and writes its use.
    pub(crate) async fn take_own_passkey(&self, account: Uuid, given: Given<'_>) -> Result<(), AccountsError> {
        let Given::Passkey { session, credential } = given else {
            return Err(AccountsError::PasskeyRefused(PasskeyRefused::Failed));
        };
        let used = self.passkey_answer(&Key::Session(session), Some(account), credential).await?;
        let mut tx = self.inner.db.write().await?;
        write_use(&mut tx, &used, None, self.now()).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Confirms administration in `viewer`'s session with one of the
    /// account's passkeys, which takes no password
    /// (accounts.md#confirming-for-administration).
    pub async fn confirm_with_passkey(&self, viewer: &SessionViewer, credential: &Value) -> Result<(), AccountsError> {
        if viewer.granted {
            return Err(AccountsError::Forbidden(crate::Forbid::ConfirmThroughProvider));
        }
        self.take_own_passkey(viewer.account, Given::Passkey { session: viewer.session, credential }).await?;
        self.confirmed_now(viewer.session).await
    }

    // The account's own ------------------------------------------------------

    /// The account's passkeys: the main profile's to see.
    pub async fn own_passkeys(&self, viewer: &SessionViewer) -> Result<OwnPasskeys, AccountsError> {
        main_profile(viewer)?;
        let place = self.passkeys_place().await?;
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", credential_id, name, added, last_used, rp_id, last_session AS "last_session: Uuid"
               FROM passkeys WHERE account_id = ?1 ORDER BY added, id"#,
            viewer.account
        )
        .fetch_all(self.inner.db.read())
        .await?;
        let passkeys = rows
            .into_iter()
            .map(|r| PasskeyView {
                id: r.id,
                credential: URL_SAFE_NO_PAD.encode(r.credential_id),
                name: r.name,
                added: r.added,
                last_used: r.last_used,
                works: place.as_ref().is_some_and(|p| p.name == r.rp_id),
                made_at: r.rp_id,
                here: r.last_session == Some(viewer.session),
            })
            .collect();
        Ok(OwnPasskeys { passkeys, place })
    }

    /// Starts adding a passkey: the options for the browser. It takes the
    /// password, and the second step where two-step is on; the password
    /// isn't asked of a session that must set two-step up before anything
    /// else, which gave it just now. Not for an account without a password,
    /// which signs in through its provider.
    pub async fn begin_adding_passkey(
        &self,
        viewer: &SessionViewer,
        password: Option<&str>,
        given: Option<Given<'_>>,
        device: &Device,
    ) -> Result<Value, AccountsError> {
        main_profile(viewer)?;
        let place = self.place_needed().await?;
        let row = sqlx::query!(
            r#"SELECT a.name, a.password_hash IS NOT NULL AS "password!: bool",
                      EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id) AS "on!: bool",
                      (SELECT p.name FROM profiles p WHERE p.account_id = a.id AND p.main = 1) AS "display!: String",
                      (SELECT COUNT(*) FROM passkeys k WHERE k.account_id = a.id) AS "count!: i64"
               FROM accounts a WHERE a.id = ?1"#,
            viewer.account
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        if !row.password {
            return Err(AccountsError::Conflict(Clash::NoPassword));
        }
        if row.count >= PASSKEYS_AT_MOST {
            return Err(AccountsError::Conflict(Clash::TooManyPasskeys));
        }
        if row.on {
            self.prove(viewer.account, needed(password)?, given, device).await?;
        } else if !viewer.two_step_setup_needed {
            self.own_password(viewer.account, needed(password)?, device).await?;
        }
        let exclude: Vec<CredentialID> =
            sqlx::query_scalar!("SELECT credential_id FROM passkeys WHERE account_id = ?1", viewer.account)
                .fetch_all(self.inner.db.read())
                .await?;
        let (options, state) = self
            .relying_party(&place)
            .await?
            .start_passkey_registration(viewer.account, &row.name, &row.display, Some(exclude))
            .map_err(|err| {
                tracing::warn!(error = %err, "a passkey's options couldn't be made");
                AccountsError::PasskeyRefused(PasskeyRefused::Failed)
            })?;
        let mut options = serde_json::to_value(options).unwrap_or_default();
        // A passkey kept on the device, which signs in without its name
        // typed: webauthn-rs asks for one only where the device prefers.
        if let Some(selection) = options.pointer_mut("/publicKey/authenticatorSelection").and_then(Value::as_object_mut)
        {
            selection.insert("residentKey".into(), Value::from("required"));
            selection.insert("requireResidentKey".into(), Value::from(true));
        }
        self.ceremonies().registering().insert(
            viewer.account,
            Registering { state, session: viewer.session, address: place.address, since: self.now() },
        );
        Ok(options)
    }

    /// Finishes adding a passkey with the browser's answer, named `name`
    /// (this browser and system, until it's renamed). Where the account
    /// must set two-step up, the passkey turns it on, with ten recovery
    /// codes, returned to show once.
    pub async fn add_passkey(
        &self,
        viewer: &SessionViewer,
        credential: &Value,
        name: &str,
    ) -> Result<PasskeyAdded, AccountsError> {
        main_profile(viewer)?;
        let name = check_name("name", name)?;
        let place = self.place_needed().await?;
        let now = self.now();
        let registering = {
            let mut registering = self.ceremonies().registering();
            match registering.remove(&viewer.account) {
                Some(r) if r.session == viewer.session && now - r.since < ms(CEREMONY_LASTS) => r,
                Some(r) if r.session != viewer.session => {
                    // Another session's: left for it.
                    registering.insert(viewer.account, r);
                    return Err(AccountsError::PasskeyRefused(PasskeyRefused::Gone));
                }
                _ => return Err(AccountsError::PasskeyRefused(PasskeyRefused::Gone)),
            }
        };
        if registering.address != place.address {
            return Err(AccountsError::PasskeyRefused(PasskeyRefused::Gone));
        }
        let answer = RegisterPublicKeyCredential::deserialize(credential)
            .map_err(|_| AccountsError::PasskeyRefused(PasskeyRefused::Failed))?;
        let passkey =
            self.relying_party(&place).await?.finish_passkey_registration(&answer, &registering.state).map_err(
                |err| {
                    tracing::info!(error = %err, account = %viewer.account, "a new passkey didn't check");
                    AccountsError::PasskeyRefused(PasskeyRefused::Failed)
                },
            )?;
        let record =
            serde_json::to_string(&passkey).map_err(|_| AccountsError::PasskeyRefused(PasskeyRefused::Failed))?;
        let cred_id = passkey.cred_id().to_vec();
        let id = self.inner.context.new_id();
        let mut tx = self.inner.db.write().await?;
        let count = sqlx::query_scalar!("SELECT COUNT(*) FROM passkeys WHERE account_id = ?1", viewer.account)
            .fetch_one(&mut *tx)
            .await?;
        if count >= PASSKEYS_AT_MOST {
            return Err(AccountsError::Conflict(Clash::TooManyPasskeys));
        }
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM passkeys WHERE credential_id = ?1) AS "taken!: bool""#,
            cred_id
        )
        .fetch_one(&mut *tx)
        .await?;
        if taken {
            return Err(AccountsError::Conflict(Clash::PasskeyAdded));
        }
        sqlx::query!(
            "INSERT INTO passkeys (id, account_id, credential_id, rp_id, name, credential, added)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            id,
            viewer.account,
            cred_id,
            place.name,
            name,
            record,
            now
        )
        .execute(&mut *tx)
        .await?;
        // Setting two-step up because it's required: the passkey is its
        // second step.
        let setting_up = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM two_step_setup_needed WHERE account_id = ?1) AS "needed!: bool""#,
            viewer.account
        )
        .fetch_one(&mut *tx)
        .await?;
        let recovery_codes = if setting_up {
            sqlx::query!("INSERT INTO two_step (account_id, created) VALUES (?1, ?2)", viewer.account, now)
                .execute(&mut *tx)
                .await?;
            Some(self.store_recovery_codes(&mut tx, viewer.account).await?)
        } else {
            None
        };
        tx.commit().await?;
        tracing::info!(account = %viewer.account, two_step_on = setting_up, "a passkey was added");
        let passkey = PasskeyView {
            id,
            credential: URL_SAFE_NO_PAD.encode(cred_id),
            name,
            added: now,
            last_used: None,
            made_at: place.name,
            works: true,
            here: false,
        };
        Ok(PasskeyAdded { passkey, recovery_codes })
    }

    /// Renames one of the account's passkeys.
    pub async fn rename_passkey(&self, viewer: &SessionViewer, id: Uuid, name: &str) -> Result<(), AccountsError> {
        main_profile(viewer)?;
        let name = check_name("name", name)?;
        let mut tx = self.inner.db.write().await?;
        let renamed =
            sqlx::query!("UPDATE passkeys SET name = ?3 WHERE id = ?1 AND account_id = ?2", id, viewer.account, name)
                .execute(&mut *tx)
                .await?;
        if renamed.rows_affected() == 0 {
            return Err(AccountsError::NotFound);
        }
        tx.commit().await?;
        Ok(())
    }

    /// Removes one of the account's passkeys. The last that works, where
    /// passkeys are the account's only second step, is refused: turning
    /// two-step off asks the password and a second step, so removing it
    /// can't do that unasked. So is one that would leave the account only
    /// its password while password sign-in is off.
    pub async fn remove_passkey(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        main_profile(viewer)?;
        let mut tx = self.inner.db.write().await?;
        let row = sqlx::query!(
            r#"SELECT EXISTS (SELECT 1 FROM working_passkeys w WHERE w.id = k.id) AS "works!: bool",
                      (SELECT COUNT(*) FROM working_passkeys w WHERE w.account_id = k.account_id) AS "working!: i64",
                      EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = k.account_id AND t.app_sealed IS NULL)
                          AS "passkeys_only!: bool"
               FROM passkeys k WHERE k.id = ?1 AND k.account_id = ?2"#,
            id,
            viewer.account
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::NotFound)?;
        if row.works && row.working == 1 && row.passkeys_only {
            return Err(AccountsError::Conflict(Clash::LastSecondStep));
        }
        sqlx::query!("DELETE FROM passkeys WHERE id = ?1", id).execute(&mut *tx).await?;
        // While password sign-in is off, every account but the owner's
        // keeps a way in other than its password, as unlinking does. One
        // made at an old name was none, so it goes anyway.
        if row.works {
            let password_only = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM password_only_accounts WHERE account_id = ?1)
                          AND EXISTS (SELECT 1 FROM sign_in_settings WHERE id = 1 AND password_sign_in = 0)
                          AS "refused!: bool""#,
                viewer.account
            )
            .fetch_one(&mut *tx)
            .await?;
            if password_only {
                return Err(AccountsError::Conflict(Clash::OnlyWayInWhileOff));
            }
        }
        tx.commit().await?;
        tracing::info!(account = %viewer.account, "a passkey was removed");
        Ok(())
    }

    /// Turns two-step on with the account's passkeys as its second step,
    /// and no authenticator app: with the password, and one of them to
    /// check it works. Ten recovery codes, returned to show once.
    pub async fn turn_on_with_passkeys(
        &self,
        viewer: &SessionViewer,
        password: Option<&str>,
        credential: &Value,
        device: &Device,
    ) -> Result<Vec<String>, AccountsError> {
        main_profile(viewer)?;
        if self.two_step_on(viewer.account).await? {
            return Err(AccountsError::Conflict(Clash::TwoStepOn));
        }
        if !viewer.two_step_setup_needed {
            self.own_password(viewer.account, needed(password)?, device).await?;
        }
        let used = self.passkey_answer(&Key::Session(viewer.session), Some(viewer.account), credential).await?;
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        write_use(&mut tx, &used, None, now).await?;
        let added = sqlx::query!(
            "INSERT INTO two_step (account_id, created) VALUES (?1, ?2) ON CONFLICT (account_id) DO NOTHING",
            viewer.account,
            now
        )
        .execute(&mut *tx)
        .await?;
        if added.rows_affected() == 0 {
            return Err(AccountsError::Conflict(Clash::TwoStepOn));
        }
        let codes = self.store_recovery_codes(&mut tx, viewer.account).await?;
        tx.commit().await?;
        tracing::info!(account = %viewer.account, "two-step sign-in was turned on with passkeys");
        Ok(codes)
    }

    /// Where passkeys belong now, from `address`, the owner's own choice
    /// when Bosh has another, `boshs`: those made at another name stop
    /// working. In `tx`, from the sign-in settings' change, which forgets
    /// the sign-ins waiting on the accounts whose two-step went off with it
    /// (returned), and calls [`Self::passkeys_moved`] once it's written.
    pub(crate) async fn move_passkeys(
        &self,
        tx: &mut Tx,
        address: &str,
        boshs: Option<&str>,
    ) -> Result<Vec<Uuid>, AccountsError> {
        put_passkeys(tx, address, boshs).await?;
        // A two-step whose passkeys were its only second step falls back on
        // its recovery codes; with none (waiting to be made, or used up),
        // nothing would let it in, so it goes off. While two-step is
        // required, those accounts set it up again at their next sign-in.
        let stranded = sqlx::query_scalar!(
            r#"DELETE FROM two_step
               WHERE app_sealed IS NULL
                 AND NOT EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = two_step.account_id)
                 AND NOT EXISTS (SELECT 1 FROM recovery_codes c WHERE c.account_id = two_step.account_id)
               RETURNING account_id AS "account!: Uuid""#
        )
        .fetch_all(&mut **tx)
        .await?;
        // Accounts left with only a password keep password sign-in on.
        crate::two_step::password_sign_in_holds(tx).await?;
        Ok(stranded)
    }

    /// Tells what follows Bosh's address where it is `now`: passkeys, and
    /// sign-ins through a provider the environment sets. One that can't
    /// follow is said in the log.
    pub async fn boshs_address(&self, now: Option<&str>, why: Follow<'_>) {
        if let Some(now) = now
            && let Err(err) = self.passkeys_follow(now, why).await
        {
            tracing::warn!("passkeys didn't move to Bosh's address: {err}");
        }
        if let Err(err) = self.sign_in_at(now).await {
            tracing::warn!("Bosh's address wasn't kept with the sign-in provider: {err}");
        }
    }

    /// Passkeys belong to Bosh's address, `now`, unless the owner chose
    /// another for them. Those that would stop working keep them where they
    /// are, unless the owner was asked.
    pub async fn passkeys_follow(&self, now: &str, why: Follow<'_>) -> Result<(), AccountsError> {
        let Some(Place { name, .. }) = Place::parse(now) else {
            tracing::warn!("passkeys can't be used at Bosh's address, {now}, so they stay where they were");
            return Ok(());
        };
        let mut tx = self.inner.db.write().await?;
        let row = sqlx::query!(
            r#"SELECT passkeys_address, passkeys_own_address AS "own: bool",
                      (SELECT COUNT(*) FROM working_passkeys WHERE rp_id <> ?1) AS "made!: i64"
               FROM sign_in_settings WHERE id = 1"#,
            name
        )
        .fetch_one(&mut *tx)
        .await?;
        let (by, asked) = match why {
            Follow::Saved { by, before } => (Some(tracing::field::display(by)), before),
            Follow::Started => (None, None),
        };
        if let Some(address) = row.passkeys_address.as_deref() {
            if address == now && !row.own {
                return Ok(());
            }
            if address != now && row.own {
                return Ok(());
            }
            if row.made > 0 && asked != Some(address) {
                tracing::warn!(
                    made = row.made,
                    "passkeys still belong to {address}: to move them, the owner opens Bosh at {now}, then Settings → Users"
                );
                return Ok(());
            }
        }
        match why {
            Follow::Saved { .. } => {
                let stranded = self.move_passkeys(&mut tx, now, Some(now)).await?;
                self.passkeys_stranded(stranded);
            }
            // None stopped working, so nobody's two-step is touched: one
            // with no way left to use it stays an administrator's to reset.
            Follow::Started => put_passkeys(&mut tx, now, Some(now)).await?,
        }
        tx.commit().await?;
        self.passkeys_moved();
        tracing::info!(by, "passkeys belong to Bosh's address, {now}");
        Ok(())
    }

    /// Ends the sign-ins waiting on accounts whose two-step went off as
    /// passkeys moved. Within the write, so a sign-in finishing meanwhile
    /// finds them ended.
    pub(crate) fn passkeys_stranded(&self, accounts: Vec<Uuid>) {
        for account in accounts {
            self.forget_waiting(account);
            tracing::info!(%account, "two-step went off: its passkeys moved away, and it had no recovery codes");
        }
    }

    /// After passkeys moved (written): challenges asked at the old address
    /// are answered nowhere now.
    pub(crate) fn passkeys_moved(&self) {
        self.ceremonies().pending().clear();
        self.ceremonies().registering().clear();
    }

    /// How many passkeys were made at each name, most first.
    pub(crate) async fn passkeys_made_at(&self) -> Result<Vec<(String, i64)>, AccountsError> {
        let rows = sqlx::query!(
            r#"SELECT rp_id, COUNT(*) AS "count!: i64" FROM passkeys GROUP BY rp_id ORDER BY 2 DESC, rp_id"#
        )
        .fetch_all(self.inner.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.rp_id, r.count)).collect())
    }
}

/// Writes a passkey's use in `tx`: its counter moved on, when it was used,
/// and the session it signed in (by its token), if it did. Refused as
/// unknown when it's gone or stopped working meanwhile.
pub(crate) async fn write_use(
    tx: &mut Tx,
    used: &Used,
    session: Option<&crate::SessionToken>,
    now: i64,
) -> Result<(), AccountsError> {
    let token_hash = session.map(|t| hash_token(t.expose()));
    let written = sqlx::query!(
        "UPDATE passkeys SET credential = ?2, last_used = ?3,
                             last_session = COALESCE((SELECT id FROM sessions WHERE token_hash = ?4), last_session)
         WHERE id = ?1 AND rp_id = (SELECT passkeys_rp_id FROM sign_in_settings WHERE id = 1)",
        used.id,
        used.credential,
        now,
        token_hash
    )
    .execute(&mut **tx)
    .await?;
    if written.rows_affected() != 1 {
        return Err(AccountsError::PasskeyRefused(PasskeyRefused::Unknown));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_secure_names() {
        let place = Place::parse("https://Bosh.Example.com/").unwrap();
        assert_eq!(place.address, "https://bosh.example.com");
        assert_eq!(place.name, "bosh.example.com");
        assert_eq!(Place::parse("https://bosh.example.com:8443").unwrap().address, "https://bosh.example.com:8443");
        assert_eq!(Place::parse("http://localhost:2674").unwrap().name, "localhost");
        for refused in [
            "http://bosh.example.com",
            "https://192.168.1.20",
            "https://[::1]",
            "http://127.0.0.1:2674",
            "https://bosh",
            "https://bosh.example.com./",
            "https://bosh.example.com/web",
            "https://bosh.example.com/?a=b",
            "https://me@bosh.example.com",
            "ftp://bosh.example.com",
            "not an address",
        ] {
            assert_eq!(Place::parse(refused), None, "{refused}");
        }
    }
}
