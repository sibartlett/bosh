//! Signing in through an OpenID Connect provider
//! ([accounts.md](../../../specs/accounts.md#openid-connect)): the `oidc`
//! kind of the accounts' identity layer ([`accounts::sso::Kind`]).
//!
//! It does two things: it starts a sign-in (the authorization code flow,
//! with PKCE `S256`, a `state` and a `nonce`), and it returns the identity
//! the provider's answer names once the ID token has passed every check
//! ([`jwt`]). The provider is reached over HTTPS, or plain HTTP on a
//! private address only, its discovery document and keys kept a while and
//! its keys read again when a token names one they don't hold.

mod jwt;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use accounts::sso::{Ask, Callback, FlowSecrets, Kind, KindError, KindFuture, KindProvider, VerifiedIdentity};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use context::Context;
use integrations::{
    Budget, Call, HeaderValue, Limits, Method, OutsideClient, OutsideError, Reach, Redactor, StatusCode,
};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use url::Url;

use crate::jwt::{Claims, Expected, Jwk, Jwks, Unverified};

/// How long a discovery document is used before it's read again.
const DISCOVERY_LASTS: Duration = Duration::from_secs(60 * 60);
/// Keys are read again for a token naming one they don't hold at most this
/// often, so a stream of forged tokens can't make the server hammer the
/// provider.
const KEYS_AGAIN_AFTER: Duration = Duration::from_secs(30);
/// How long a call to the provider may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// The largest answer read from it.
const ANSWER_AT_MOST: usize = 512 * 1024;
/// The longest setting kept.
const SETTING_AT_MOST: usize = 2048;
/// Groups read from one identity, at most.
const GROUPS_AT_MOST: usize = 512;

/// The `oidc` kind.
pub struct Oidc {
    context: Context,
    /// For HTTPS: anywhere, a provider on the local network included.
    secure: OutsideClient,
    /// For plain HTTP: the local network and this computer only.
    private: OutsideClient,
    cache: Mutex<HashMap<String, Cached>>,
}

/// An issuer's discovery document and keys, as last read.
struct Cached {
    discovery: Arc<Discovery>,
    read_at: i64,
    keys: Arc<Vec<Jwk>>,
    keys_read_at: Option<i64>,
}

/// What the issuer's discovery document says, as it's used.
#[derive(Debug, Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    userinfo_endpoint: Option<String>,
    #[serde(default)]
    end_session_endpoint: Option<String>,
    #[serde(default)]
    scopes_supported: Option<Vec<String>>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    code_challenge_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    response_types_supported: Option<Vec<String>>,
}

/// The provider's settings, as they're kept.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Settings {
    issuer: String,
    client_id: String,
}

impl Settings {
    fn read(settings: &Value) -> Result<Self, KindError> {
        let field = |name: &'static str| {
            settings
                .get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty() && v.len() <= SETTING_AT_MOST && !v.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or(KindError::Setting(name))
        };
        let issuer = field("issuer")?;
        let url = Url::parse(&issuer).map_err(|_| KindError::Setting("issuer"))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(KindError::Setting("issuer"));
        }
        Ok(Self { issuer, client_id: field("client_id")? })
    }

    fn value(&self) -> Value {
        serde_json::json!({ "issuer": self.issuer, "client_id": self.client_id })
    }
}

/// Whether `issuer` can be a provider's issuer: an address, not checked
/// with the provider.
pub fn valid_issuer(issuer: &str) -> bool {
    Settings::read(&serde_json::json!({ "issuer": issuer, "client_id": "any" })).is_ok()
}

/// Whether `text` can be a client id, or a client secret.
pub fn valid_credential(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && text.len() <= SETTING_AT_MOST && !text.chars().any(char::is_control)
}

/// A token endpoint's answer.
#[derive(Deserialize)]
struct Tokens {
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
}

/// The token endpoint's call for `code`: the client's secret as HTTP Basic
/// where the endpoint takes it (`basic`), else in the form.
fn token_call(
    url: Url,
    settings: &Settings,
    provider: &KindProvider<'_>,
    flow: &FlowSecrets,
    code: &str,
    basic: bool,
) -> Result<Call, KindError> {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("redirect_uri", provider.redirect)
        .append_pair("code_verifier", &flow.verifier);
    let mut call = Call::new(Method::POST, url);
    match provider.secret {
        // RFC 6749 § 2.3.1: each form-encoded, then joined.
        Some(secret) if basic => {
            let encode = |v: &str| url::form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>();
            let pair = format!("{}:{}", encode(&settings.client_id), encode(secret));
            let value = HeaderValue::from_str(&format!("Basic {}", STANDARD.encode(pair)))
                .map_err(|_| KindError::Setting("client_secret"))?;
            call.headers.insert("authorization", value);
        }
        Some(secret) => {
            form.append_pair("client_id", &settings.client_id).append_pair("client_secret", secret);
        }
        None => {
            form.append_pair("client_id", &settings.client_id);
        }
    }
    call.headers.insert("content-type", HeaderValue::from_static("application/x-www-form-urlencoded"));
    call.headers.insert("accept", HeaderValue::from_static("application/json"));
    call.body = Some(form.finish().into_bytes());
    Ok(call)
}

/// An OAuth error's answer.
#[derive(Deserialize)]
struct OauthError {
    error: String,
}

impl Cached {
    /// `discovery`, read at `now`, its keys not yet.
    fn new(discovery: Arc<Discovery>, now: i64) -> Self {
        Self { discovery, read_at: now, keys: Arc::new(Vec::new()), keys_read_at: None }
    }
}

/// The ID token's claims, if one of `keys` fits it and checks its signature.
fn check_by(unverified: &Unverified, keys: &[Jwk]) -> Result<Claims, KindError> {
    let candidates = unverified.candidates(keys);
    if candidates.is_empty() {
        return Err(KindError::Refused("no key of the issuer's fits the ID token".to_owned()));
    }
    unverified.verify(&candidates).map_err(KindError::Refused)
}

/// An address the provider gave, read.
fn parsed(address: &str) -> Result<Url, KindError> {
    Url::parse(address).map_err(|_| KindError::Refused("an address can't be read".to_owned()))
}

fn unreachable(err: &OutsideError) -> KindError {
    KindError::Unreachable(err.to_string())
}

impl Oidc {
    pub fn new(context: Context) -> Result<Self, OutsideError> {
        let client = |reach| {
            let budget = Budget::new(context.clone(), Limits::default());
            OutsideClient::new(context.clone(), reach, budget, Redactor::default())
        };
        Ok(Self::with_clients(context.clone(), client(Reach::Local)?, client(Reach::Private)?))
    }

    /// The kind with its clients given: `secure` for HTTPS, `private` for
    /// plain HTTP, which must reach only private addresses (for tests that
    /// stand a provider in a container in for a real one).
    pub fn with_clients(context: Context, secure: OutsideClient, private: OutsideClient) -> Self {
        Self { context, secure, private, cache: Mutex::new(HashMap::new()) }
    }

    fn now_secs(&self) -> i64 {
        self.context.now_ms().div_euclid(1000)
    }

    /// `address`, if the provider may be reached there: HTTPS, or plain
    /// HTTP to a private address. Checked as discovery reads the addresses;
    /// after, the plain HTTP client checks it again as each name is looked
    /// up ([`Reach::Private`]).
    async fn usable(&self, address: &str) -> Result<Url, KindError> {
        let url = parsed(address)?;
        match url.scheme() {
            "https" => Ok(url),
            "http" => match Reach::of(&url).await {
                Ok(Reach::Public) => Err(KindError::NotSecure),
                Ok(_) => Ok(url),
                Err(err) => Err(unreachable(&err)),
            },
            _ => Err(KindError::NotSecure),
        }
    }

    async fn send(&self, call: Call) -> Result<integrations::Answer, KindError> {
        let call = call.interactive().timeout(CALL_TIMEOUT).at_most(ANSWER_AT_MOST);
        let client = if call.url.scheme() == "https" { &self.secure } else { &self.private };
        match client.send(call).await {
            Ok(answer) => Ok(answer),
            Err(OutsideError::Forbidden { .. } | OutsideError::InsecureRedirect { .. }) => Err(KindError::NotSecure),
            Err(err) => Err(unreachable(&err)),
        }
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, url: Url) -> Result<T, KindError> {
        let mut call = Call::get(url);
        call.headers.insert("accept", HeaderValue::from_static("application/json"));
        let answer = self.send(call).await?;
        if !answer.status.is_success() {
            return Err(KindError::Unreachable(format!("it answered {}", answer.status)));
        }
        serde_json::from_slice(&answer.body).map_err(|_| KindError::Unreachable("its answer can't be read".to_owned()))
    }

    /// Reads `issuer`'s discovery document, checking it names the issuer
    /// exactly and the flow this kind uses.
    async fn discover(&self, issuer: &str) -> Result<Discovery, KindError> {
        let address = format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/'));
        let discovery: Discovery = self.get_json(self.usable(&address).await?).await?;
        if discovery.issuer != issuer {
            return Err(KindError::WrongIssuer);
        }
        if discovery.response_types_supported.as_ref().is_some_and(|r| !r.iter().any(|r| r == "code")) {
            return Err(KindError::Refused("the provider doesn't offer the authorization code flow".to_owned()));
        }
        if discovery.code_challenge_methods_supported.as_ref().is_some_and(|m| !m.iter().any(|m| m == "S256")) {
            return Err(KindError::Refused("the provider doesn't offer PKCE with S256".to_owned()));
        }
        // Every address it gives is held to the same rule as the issuer's.
        for address in [&discovery.authorization_endpoint, &discovery.token_endpoint, &discovery.jwks_uri] {
            self.usable(address).await?;
        }
        for address in [&discovery.userinfo_endpoint, &discovery.end_session_endpoint].into_iter().flatten() {
            self.usable(address).await?;
        }
        Ok(discovery)
    }

    /// The issuer's discovery document, as last read if that's recent.
    async fn discovery(&self, issuer: &str) -> Result<Arc<Discovery>, KindError> {
        let now = self.context.now_ms();
        if let Some(cached) = self.cache.lock().await.get(issuer)
            && now - cached.read_at < context::ms(DISCOVERY_LASTS)
        {
            return Ok(cached.discovery.clone());
        }
        let discovery = Arc::new(self.discover(issuer).await?);
        let mut cache = self.cache.lock().await;
        let entry = cache.entry(issuer.to_owned()).or_insert_with(|| Cached::new(discovery.clone(), now));
        if entry.discovery.jwks_uri != discovery.jwks_uri {
            entry.keys = Arc::new(Vec::new());
            entry.keys_read_at = None;
        }
        entry.discovery = discovery.clone();
        entry.read_at = now;
        Ok(discovery)
    }

    /// The issuer's keys: as last read within the hour, or read again
    /// when `again` and they weren't just read. Keys the provider has
    /// withdrawn are trusted an hour at most.
    async fn keys(&self, issuer: &str, discovery: &Discovery, again: bool) -> Result<Arc<Vec<Jwk>>, KindError> {
        let now = self.context.now_ms();
        if let Some(cached) = self.cache.lock().await.get(issuer)
            && let Some(read_at) = cached.keys_read_at
        {
            let fresh = now - read_at < context::ms(DISCOVERY_LASTS);
            let recently = now - read_at < context::ms(KEYS_AGAIN_AFTER);
            if fresh && (!again || recently) {
                return Ok(cached.keys.clone());
            }
        }
        let jwks: Jwks = self.get_json(parsed(&discovery.jwks_uri)?).await?;
        let keys = Arc::new(jwks.signing());
        if let Some(cached) = self.cache.lock().await.get_mut(issuer) {
            cached.keys = keys.clone();
            cached.keys_read_at = Some(now);
        }
        Ok(keys)
    }

    /// The ID token's claims, its signature checked by the issuer's keys:
    /// read again once when none of them fits it or checks it (the
    /// provider rotated them, perhaps keeping a key's id, or naming none).
    async fn verified(&self, issuer: &str, discovery: &Discovery, token: &str) -> Result<Claims, KindError> {
        let unverified = Unverified::parse(token).map_err(KindError::Refused)?;
        let keys = self.keys(issuer, discovery, false).await?;
        let first = check_by(&unverified, &keys);
        if first.is_ok() {
            return first;
        }
        let again = self.keys(issuer, discovery, true).await?;
        if Arc::ptr_eq(&again, &keys) {
            return first;
        }
        check_by(&unverified, &again)
    }

    /// Exchanges the callback's code for tokens.
    async fn exchange(
        &self,
        settings: &Settings,
        discovery: &Discovery,
        provider: &KindProvider<'_>,
        flow: &FlowSecrets,
        code: &str,
    ) -> Result<Tokens, KindError> {
        let url = parsed(&discovery.token_endpoint)?;
        let basic = discovery
            .token_endpoint_auth_methods_supported
            .as_ref()
            .is_none_or(|m| m.iter().any(|m| m == "client_secret_basic"));
        let call = token_call(url, settings, provider, flow, code, basic)?;
        let answer = self.send(call).await?;
        if answer.status == StatusCode::BAD_REQUEST || answer.status == StatusCode::UNAUTHORIZED {
            let error = serde_json::from_slice::<OauthError>(&answer.body).map(|e| e.error).unwrap_or_default();
            return Err(match error.as_str() {
                "invalid_client" | "unauthorized_client" => KindError::TurnedDown(error),
                "" => KindError::TurnedDown(format!("it answered {}", answer.status)),
                _ => KindError::Refused(format!("the token endpoint said {error}")),
            });
        }
        if !answer.status.is_success() {
            return Err(KindError::Unreachable(format!("its token endpoint answered {}", answer.status)));
        }
        serde_json::from_slice(&answer.body)
            .map_err(|_| KindError::Unreachable("its token endpoint's answer can't be read".to_owned()))
    }

    /// Userinfo's claims, for the groups (and name) the ID token left out:
    /// only when its `sub` is the token's.
    async fn userinfo(&self, discovery: &Discovery, access_token: &str, sub: &str) -> Option<Claims> {
        let address = discovery.userinfo_endpoint.as_deref()?;
        let url = parsed(address).ok()?;
        let mut call = Call::get(url);
        let bearer = HeaderValue::from_str(&format!("Bearer {access_token}")).ok()?;
        call.headers.insert("authorization", bearer);
        call.headers.insert("accept", HeaderValue::from_static("application/json"));
        let answer = self.send(call).await.ok().filter(|a| a.status.is_success())?;
        let claims: Claims = serde_json::from_slice(&answer.body).ok()?;
        if claims.sub.as_deref() == Some(sub) {
            Some(claims)
        } else {
            tracing::info!("a sign-in provider's userinfo named another subject: its groups aren't read");
            None
        }
    }

    async fn finish_flow(
        &self,
        provider: KindProvider<'_>,
        flow: &FlowSecrets,
        callback: &Callback,
    ) -> Result<VerifiedIdentity, KindError> {
        let settings = Settings::read(provider.settings)?;
        // The layer found the flow by its state: this is that, said again.
        if callback.get("state") != Some(flow.state.as_str()) {
            return Err(KindError::Refused("the callback's state isn't the flow's".to_owned()));
        }
        if let Some(error) = callback.get("error") {
            // What it said, for the log: its own words, cut short.
            let said: String = match callback.get("error_description") {
                Some(description) => format!("{error}: {description}"),
                None => error.to_owned(),
            }
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
            return Err(match error {
                "access_denied"
                | "login_required"
                | "consent_required"
                | "interaction_required"
                | "account_selection_required" => KindError::Denied,
                // Even a provider's "the client is wrong" comes back through
                // the browser, which anyone can send: it's never taken as the
                // provider turning Bosh down, which the owner's settings show
                // (only the server's own calls to it say that).
                _ => KindError::Refused(format!("the provider said {said}")),
            });
        }
        // RFC 9207: where the provider names itself, it's the issuer.
        if callback.get("iss").is_some_and(|iss| iss != settings.issuer) {
            return Err(KindError::Refused("the callback's iss is another issuer".to_owned()));
        }
        let code = callback.get("code").filter(|c| !c.is_empty()).ok_or(KindError::Refused("no code".to_owned()))?;
        let discovery = self.discovery(&settings.issuer).await?;
        let tokens = self.exchange(&settings, &discovery, &provider, flow, code).await?;
        if tokens.token_type.as_deref().is_some_and(|t| !t.eq_ignore_ascii_case("bearer")) {
            return Err(KindError::Refused("the token isn't a bearer token".to_owned()));
        }
        let id_token = tokens.id_token.ok_or(KindError::Refused("no ID token".to_owned()))?;
        let claims = self.verified(&settings.issuer, &discovery, &id_token).await?;
        let expected = Expected {
            issuer: &settings.issuer,
            client_id: &settings.client_id,
            nonce: &flow.nonce,
            now: self.now_secs(),
        };
        claims.check(&expected).map_err(KindError::Refused)?;
        let subject = claims.sub.clone().unwrap_or_default();
        let from_userinfo = match (&claims.groups, &tokens.access_token) {
            (None, Some(access)) => self.userinfo(&discovery, access, &subject).await,
            _ => None,
        };
        let groups = claims
            .groups
            .as_ref()
            .or(from_userinfo.as_ref().and_then(|u| u.groups.as_ref()))
            .map(jwt::OneOrMany::strings)
            .unwrap_or_default()
            .into_iter()
            .filter(|g| !g.is_empty() && g.chars().count() <= accounts::sso::GROUP_AT_MOST)
            .take(GROUPS_AT_MOST)
            .collect();
        let name = claims
            .preferred_username
            .clone()
            .or(from_userinfo.as_ref().and_then(|u| u.preferred_username.clone()))
            .or(claims.name.clone());
        Ok(VerifiedIdentity {
            subject,
            name,
            groups,
            second_factor: claims.second_factor(),
            auth_time: claims.auth_time.map(|t| (t as i64).saturating_mul(1000)),
            sign_out_hint: Some(id_token),
        })
    }

    async fn start_flow(&self, provider: KindProvider<'_>, flow: &FlowSecrets, ask: Ask) -> Result<String, KindError> {
        let settings = Settings::read(provider.settings)?;
        let discovery = self.discovery(&settings.issuer).await?;
        let mut url = parsed(&discovery.authorization_endpoint)?;
        let supported = |scope: &str| discovery.scopes_supported.as_ref().is_some_and(|s| s.iter().any(|s| s == scope));
        let mut scope = vec!["openid"];
        if discovery.scopes_supported.is_none() || supported("profile") {
            scope.push("profile");
        }
        if supported("groups") {
            scope.push("groups");
        }
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(flow.verifier.as_bytes()));
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", &settings.client_id)
                .append_pair("redirect_uri", provider.redirect)
                .append_pair("scope", &scope.join(" "))
                .append_pair("state", &flow.state)
                .append_pair("nonce", &flow.nonce)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
            if ask.fresh || ask.show_sign_in {
                query.append_pair("prompt", "login");
            }
            if ask.fresh {
                query.append_pair("max_age", "0");
            }
        }
        Ok(url.into())
    }
}

impl Kind for Oidc {
    fn name(&self) -> &'static str {
        "oidc"
    }

    fn check<'a>(&'a self, settings: &'a Value) -> KindFuture<'a, Result<Value, KindError>> {
        Box::pin(async move {
            let mut settings = Settings::read(settings)?;
            // The issuer as typed, but for a slash at its end the provider's
            // own issuer has and it didn't (or the other way): the provider's.
            let discovery = match self.discover(&settings.issuer).await {
                Err(KindError::WrongIssuer) => {
                    let other = match settings.issuer.strip_suffix('/') {
                        Some(without) => without.to_owned(),
                        None => format!("{}/", settings.issuer),
                    };
                    let found = self.discover(&other).await.map_err(|_| KindError::WrongIssuer)?;
                    settings.issuer = other;
                    found
                }
                other => other?,
            };
            let cached = Cached::new(Arc::new(discovery), self.context.now_ms());
            self.cache.lock().await.insert(settings.issuer.clone(), cached);
            Ok(settings.value())
        })
    }

    fn same_provider(&self, a: &Value, b: &Value) -> bool {
        // A slash at its end aside, as `check` settles that.
        let issuer = |v: &Value| {
            v.get("issuer").and_then(Value::as_str).map(|i| i.trim().strip_suffix('/').unwrap_or(i.trim()).to_owned())
        };
        issuer(a).is_some() && issuer(a) == issuer(b)
    }

    fn start<'a>(
        &'a self,
        provider: KindProvider<'a>,
        flow: &'a FlowSecrets,
        ask: Ask,
    ) -> KindFuture<'a, Result<String, KindError>> {
        Box::pin(self.start_flow(provider, flow, ask))
    }

    fn finish<'a>(
        &'a self,
        provider: KindProvider<'a>,
        flow: &'a FlowSecrets,
        callback: &'a Callback,
    ) -> KindFuture<'a, Result<VerifiedIdentity, KindError>> {
        Box::pin(self.finish_flow(provider, flow, callback))
    }

    fn sign_out_address<'a>(
        &'a self,
        provider: KindProvider<'a>,
        hint: Option<&'a str>,
        back_to: &'a str,
    ) -> KindFuture<'a, Option<String>> {
        Box::pin(async move {
            let settings = Settings::read(provider.settings).ok()?;
            let discovery = self.discovery(&settings.issuer).await.ok()?;
            let mut url = parsed(discovery.end_session_endpoint.as_deref()?).ok()?;
            {
                let mut query = url.query_pairs_mut();
                if let Some(hint) = hint {
                    query.append_pair("id_token_hint", hint);
                }
                query.append_pair("client_id", &settings.client_id).append_pair("post_logout_redirect_uri", back_to);
            }
            Some(url.into())
        })
    }
}
