//! Web push (notifications.md#channels): the server's VAPID keys, made
//! once and sealed with `secret.key`'s secrets; each browser's
//! subscription, one per profile and device, sealed the same way; and
//! sending by the Web Push standard (RFC 8030, its messages encrypted by
//! RFC 8291, the server named by RFC 8292). A subscription the push
//! service says is gone (`404`, `410`) is dropped.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use context::Context;
use db::{Db, DbError};
use integrations::{Budget, Call, Limits, Method, OutsideClient, Reach, Redactor, Secret};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToSec1Point as _;
use serde::{Deserialize, Serialize};
use tokio::sync::OnceCell;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

use seal::{Sealed, Sealer};

use crate::topic::TopicKey;

/// What the key web push's secrets are sealed with is derived for: a
/// new purpose, or a new way of sealing, gets a new name.
const PURPOSE: &[u8] = b"bosh notifications: web push, XChaCha20-Poly1305, v1";
/// Push subscriptions a profile may have: one a device (notifications.md#limits).
pub const PER_PROFILE: i64 = 10;
/// The longest endpoint taken: push services' are a few hundred characters.
pub const ENDPOINT_AT_MOST: usize = 2048;
/// The largest message sent, before it's encrypted: push services take
/// 4 KiB with the encryption's own bytes.
pub const MESSAGE_AT_MOST: usize = 3000;
/// Who the server says it is to push services (VAPID's `sub`): the
/// project's site, never a person's address.
pub const CONTACT: &str = "https://bosh.media";
/// How long a push service keeps a message for a device that's off.
const KEPT_FOR: Duration = Duration::from_secs(12 * 60 * 60);
/// How long a VAPID signature holds: within the 24 hours RFC 8292 allows.
const SIGNED_FOR: Duration = Duration::from_secs(12 * 60 * 60);
/// The largest answer read from a push service: its status is what
/// counts, but an error page is read whole.
const ANSWER_AT_MOST: usize = 64 * 1024;
/// A push that didn't go is tried again after this (notifications.md#errors).
pub const RETRY_AFTER: i64 = 20 * 60 * 1000;
/// Tries in all before a push is given up.
pub const TRIES: u32 = 3;
/// What the VAPID key is sealed to.
const VAPID_AAD: &[u8] = b"vapid";

/// The push services' hosts a subscription may name: the browsers' own.
/// Anything else is refused, so a subscription can't make the server send
/// requests anywhere it likes.
#[derive(Debug, Clone)]
pub struct Hosts(Vec<String>);

impl Hosts {
    /// The push services of Chrome and other Chromium browsers (Firebase
    /// Cloud Messaging), Firefox (Mozilla's autopush), Safari (Apple's)
    /// and Edge (Windows' notification service). A name starting with a
    /// dot is a domain and every host under it.
    pub fn known() -> Self {
        Self::only([
            "fcm.googleapis.com",
            "android.googleapis.com",
            "updates.push.services.mozilla.com",
            "web.push.apple.com",
            ".push.apple.com",
            ".notify.windows.com",
        ])
    }

    /// These hosts alone: for tests, and for a push service added later.
    pub fn only<S: Into<String>>(hosts: impl IntoIterator<Item = S>) -> Self {
        Self(hosts.into_iter().map(Into::into).collect())
    }

    fn allows(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.0.iter().any(|known| match known.strip_prefix('.') {
            Some(domain) => host.strip_suffix(domain).is_some_and(|under| under.ends_with('.') && under.len() > 1),
            None => host == *known,
        })
    }
}

/// A browser's subscription, as `PushSubscription.toJSON()` gives it.
#[derive(Clone, Serialize, Deserialize)]
pub struct Subscription {
    /// The push service's address for this browser: a secret, as anyone
    /// holding it with the keys can send to it.
    pub endpoint: String,
    /// The browser's P-256 public key, base64url.
    pub p256dh: String,
    /// The browser's 16-byte authentication secret, base64url.
    pub auth: String,
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Subscription(…)")
    }
}

/// A subscription checked: where it goes and its keys, read.
struct Checked {
    endpoint: Url,
    public: p256::PublicKey,
    auth: [u8; 16],
}

impl Subscription {
    fn check(&self, hosts: &Hosts) -> Result<Checked, PushError> {
        if self.endpoint.len() > ENDPOINT_AT_MOST {
            return Err(PushError::Endpoint);
        }
        let endpoint = Url::parse(&self.endpoint).map_err(|_| PushError::Endpoint)?;
        // https on its usual port, at a push service's host: never a
        // password in it, or anything the outside client would refuse.
        let host = endpoint.host_str().unwrap_or_default();
        if endpoint.scheme() != "https"
            || endpoint.port().is_some()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || !hosts.allows(host)
        {
            return Err(PushError::Endpoint);
        }
        let public = URL_SAFE_NO_PAD
            .decode(self.p256dh.trim_end_matches('='))
            .ok()
            .filter(|key| key.len() == 65)
            .and_then(|key| p256::PublicKey::from_sec1_bytes(&key).ok())
            .ok_or(PushError::Keys)?;
        let auth = URL_SAFE_NO_PAD
            .decode(self.auth.trim_end_matches('='))
            .ok()
            .and_then(|auth| <[u8; 16]>::try_from(auth.as_slice()).ok())
            .ok_or(PushError::Keys)?;
        Ok(Checked { endpoint, public, auth })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PushError {
    /// No such device of the account's, or no subscription.
    #[error("not found")]
    NotFound,
    /// The endpoint isn't an https address of a known push service.
    #[error("the subscription's endpoint isn't a push service's")]
    Endpoint,
    /// The subscription's keys aren't a P-256 key and a 16-byte secret.
    #[error("the subscription's keys can't be read")]
    Keys,
    /// The profile has [`PER_PROFILE`] subscriptions.
    #[error("the profile has as many push subscriptions as it may")]
    LimitReached,
    /// The message is longer than [`MESSAGE_AT_MOST`].
    #[error("the message is too long to push")]
    TooLong,
    /// A key or subscription was sealed with another `secret.key`.
    #[error("web push's keys can't be read: they were sealed with another secret.key")]
    Unreadable,
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for PushError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

/// How a push went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// The push service took it.
    Delivered,
    /// The push service says the subscription is gone: it was dropped.
    Gone,
    /// It didn't go: why, without the endpoint. Tried again
    /// [`RETRY_AFTER`] later, [`TRIES`] times in all; `gave_up` on the
    /// last, and it isn't tried again.
    Failed { why: String, gave_up: bool },
    /// An earlier try failed, and the next isn't due yet: nothing was sent.
    NotYet,
}

/// Sends a request to a push service: the outside client, or a fake.
pub trait Transport: Send + Sync + 'static {
    /// POSTs `body` with `headers` to `url`: the answer's status, or why
    /// there was none (never naming the endpoint's path).
    fn post<'a>(
        &'a self,
        url: &'a Url,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<u16, String>> + Send + 'a>>;
}

/// Pushes through the outside client: the public internet only.
pub struct HttpTransport {
    client: OutsideClient,
}

impl HttpTransport {
    pub fn new(context: Context) -> Result<Self, integrations::OutsideError> {
        let budget = Budget::new(context.clone(), Limits::default());
        Ok(Self { client: OutsideClient::new(context, Reach::Public, budget, Redactor::default())? })
    }
}

impl Transport for HttpTransport {
    fn post<'a>(
        &'a self,
        url: &'a Url,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<u16, String>> + Send + 'a>> {
        Box::pin(async move {
            let mut call =
                Call::new(Method::POST, url.clone()).timeout(Duration::from_secs(30)).at_most(ANSWER_AT_MOST);
            for (name, value) in headers {
                let Ok(value) = value.parse() else { return Err(format!("a {name} header can't be written")) };
                call.headers.insert(name, value);
            }
            call.body = Some(body);
            // The endpoint's path is the subscription's secret: kept out of
            // what the client logs.
            let client = self.client.redacting(&Redactor::new([&Secret::new(url.path().to_owned())]));
            match client.send(call).await {
                Ok(answer) => Ok(answer.status.as_u16()),
                Err(err) => Err(err.to_string()),
            }
        })
    }
}

/// The server's VAPID key pair.
struct Vapid {
    signing: SigningKey,
    /// The public key, uncompressed, as browsers take it
    /// (`applicationServerKey`).
    public: Vec<u8>,
}

/// Web push: keys, subscriptions and sending. Cheap to clone.
#[derive(Clone)]
pub struct Push {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    db: Db,
    seal: Sealer,
    topics: TopicKey,
    transport: Arc<dyn Transport>,
    hosts: Hosts,
    vapid: OnceCell<Vapid>,
    /// Pushes that didn't go, by profile and device: tries, and when the
    /// next is due. In memory: a restart tries again at once.
    retries: Mutex<HashMap<(Uuid, Uuid), (u32, i64)>>,
}

/// What a device was last told, and its subscription's ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subscribed {
    pub profile: Uuid,
    pub device: Uuid,
    /// The profile's last check-in on the device (or when it subscribed).
    pub seen: i64,
    pub told: crate::Told,
}

impl Push {
    /// Web push for the server whose `secret.key` holds `secret_key`,
    /// sending through `transport` to subscriptions at `hosts`.
    pub fn new(context: Context, db: Db, secret_key: &[u8; 32], transport: Arc<dyn Transport>, hosts: Hosts) -> Self {
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                seal: Sealer::derive(secret_key, PURPOSE),
                topics: TopicKey::derive(secret_key),
                transport,
                hosts,
                vapid: OnceCell::new(),
                retries: Mutex::new(HashMap::new()),
            }),
        }
    }

    fn now(&self) -> i64 {
        self.inner.context.now_ms()
    }

    /// A session still holds if it was used since the first and began
    /// since the second (`accounts::SESSION_IDLE`, `SESSION_AT_MOST`).
    fn sessions_from(&self) -> (i64, i64) {
        let ms = |d: std::time::Duration| i64::try_from(d.as_millis()).unwrap_or(i64::MAX);
        let now = self.now();
        (now.saturating_sub(ms(accounts::SESSION_IDLE)), now.saturating_sub(ms(accounts::SESSION_AT_MOST)))
    }

    /// The server's VAPID key pair: made at first need, and kept.
    async fn vapid(&self) -> Result<&Vapid, PushError> {
        self.inner.vapid.get_or_try_init(|| self.load_or_make_vapid()).await
    }

    async fn load_or_make_vapid(&self) -> Result<Vapid, PushError> {
        let kept = sqlx::query!("SELECT nonce, sealed FROM push_keys WHERE id = 1")
            .fetch_optional(self.inner.db.read())
            .await?;
        if let Some(row) = &kept
            && let Some(vapid) = self.open_vapid(&Sealed { nonce: row.nonce.clone(), sealed: row.sealed.clone() })
        {
            return Ok(vapid);
        }
        // A scalar from the server's random numbers: almost every 32 bytes
        // is one, and the rare one that isn't is drawn again.
        let secret = loop {
            let mut bytes = Zeroizing::new([0u8; 32]);
            self.inner.context.random().fill(bytes.as_mut());
            if let Ok(secret) = p256::SecretKey::from_slice(bytes.as_ref()) {
                break secret;
            }
        };
        let sealed = self.inner.seal.seal(self.inner.context.random(), VAPID_AAD, secret.to_bytes().as_slice());
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        if kept.is_some() {
            // Sealed with another secret.key (a restore without it): a new
            // pair, and the browsers subscribe again, as their
            // subscriptions were to the old one and can't be read either.
            tracing::warn!(
                "web push's key can't be read with this secret.key: a new one is made, and browsers turn push on again"
            );
            sqlx::query!("DELETE FROM push_subscriptions").execute(&mut *tx).await?;
            self.retries().clear();
        }
        // The one writer: nothing made another in between.
        sqlx::query!(
            "INSERT INTO push_keys (id, nonce, sealed, created) VALUES (1, ?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET nonce = excluded.nonce, sealed = excluded.sealed, created = excluded.created",
            sealed.nonce,
            sealed.sealed,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.open_vapid(&sealed).ok_or(PushError::Unreadable)
    }

    fn open_vapid(&self, sealed: &Sealed) -> Option<Vapid> {
        let bytes = self.inner.seal.open(VAPID_AAD, sealed)?;
        let signing = SigningKey::from_slice(&bytes).ok()?;
        let public = signing.verifying_key().as_affine().to_sec1_point(false).as_bytes().to_vec();
        Some(Vapid { signing, public })
    }

    /// The server's public key, base64url, for browsers to subscribe with
    /// (`applicationServerKey`).
    pub async fn public_key(&self) -> Result<String, PushError> {
        Ok(URL_SAFE_NO_PAD.encode(&self.vapid().await?.public))
    }

    /// Keeps `profile`'s subscription on `device`, replacing the one
    /// before it there: at most [`PER_PROFILE`] a profile. What the device
    /// was told is kept. `devices` are the account's devices now, as
    /// playback has them (the caller checks `device` is one): the
    /// profile's subscriptions on any other, forgotten since, are dropped.
    pub async fn subscribe(
        &self,
        profile: Uuid,
        device: Uuid,
        session: Option<Uuid>,
        devices: &[Uuid],
        subscription: &Subscription,
    ) -> Result<(), PushError> {
        self.subscribe_browser(profile, device, session, devices, subscription, true).await
    }

    /// All registered browsers of the account, including those that
    /// cannot keep offline copies.
    pub async fn browsers(&self, account: Uuid) -> Result<Vec<Uuid>, PushError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM account_devices WHERE account_id=?1 AND app IS NULL"#,
            account
        )
        .fetch_all(self.inner.db.read())
        .await?)
    }

    pub async fn subscribe_browser(
        &self,
        profile: Uuid,
        device: Uuid,
        session: Option<Uuid>,
        devices: &[Uuid],
        subscription: &Subscription,
        downloads: bool,
    ) -> Result<(), PushError> {
        subscription.check(&self.inner.hosts)?;
        let plain = Zeroizing::new(serde_json::to_vec(subscription).unwrap_or_default());
        let sealed = self.inner.seal.seal(self.inner.context.random(), &bound_to(profile, device), &plain);
        let now = self.now();
        let (idle_since, began_after) = self.sessions_from();
        let mut tx = self.inner.db.write().await?;
        if let Some(id) = session
            && sqlx::query!("SELECT 1 AS found FROM sessions WHERE id=?1 AND profile_id=?2", id, profile)
                .fetch_optional(&mut *tx)
                .await?
                .is_none()
        {
            return Err(PushError::NotFound);
        }
        // Those whose session ended, its row not yet gone, go too: told
        // nothing ([`Push::all`]), they'd hold a place for nothing.
        let others = sqlx::query!(
            r#"SELECT p.device_id AS "device!: Uuid",
                      p.session_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = p.session_id
                          AND s.last_used >= ?3 AND s.created >= ?4) AS "ended!: bool"
               FROM push_subscriptions p WHERE p.profile_id = ?1 AND p.device_id <> ?2"#,
            profile,
            device,
            idle_since,
            began_after
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut kept = 0;
        for row in others {
            let other = row.device;
            if devices.contains(&other) && !row.ended {
                kept += 1;
            } else {
                sqlx::query!("DELETE FROM push_subscriptions WHERE profile_id = ?1 AND device_id = ?2", profile, other)
                    .execute(&mut *tx)
                    .await?;
                self.settled(profile, other);
            }
        }
        if kept >= PER_PROFILE {
            return Err(PushError::LimitReached);
        }
        let before = sqlx::query!(
            "SELECT nonce, sealed FROM push_subscriptions WHERE profile_id = ?1 AND device_id = ?2",
            profile,
            device
        )
        .fetch_optional(&mut *tx)
        .await?;
        let same_endpoint = before.is_some_and(|row| {
            self.open_subscription(profile, device, row.nonce, row.sealed)
                .is_some_and(|before| before.endpoint == subscription.endpoint)
        });
        if !same_endpoint {
            sqlx::query!("DELETE FROM notification_push WHERE profile=?1 AND device=?2", profile, device)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query!(
            "INSERT INTO push_subscriptions (profile_id, device_id, nonce, sealed, created, seen, session_id, downloads)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7)
             ON CONFLICT (profile_id, device_id) DO UPDATE SET nonce = excluded.nonce, sealed = excluded.sealed,
                 session_id = excluded.session_id, downloads = excluded.downloads",
            profile,
            device,
            sealed.nonce,
            sealed.sealed,
            now,
            session,
            downloads
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        // A new endpoint starts its tries afresh; the same one sent again
        // (as a browser does each time Bosh opens) keeps waiting.
        if !same_endpoint {
            self.settled(profile, device);
        }
        Ok(())
    }

    /// Drops `profile`'s subscription on `device`: whether there was one.
    pub async fn unsubscribe(&self, profile: Uuid, device: Uuid) -> Result<bool, PushError> {
        let mut tx = self.inner.db.write().await?;
        let gone =
            sqlx::query!("DELETE FROM push_subscriptions WHERE profile_id = ?1 AND device_id = ?2", profile, device)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        tx.commit().await?;
        self.settled(profile, device);
        Ok(gone > 0)
    }

    /// Drops the subscription sealed as `nonce` says, and not one the
    /// browser sent since in its place.
    async fn drop_sent_to(&self, profile: Uuid, device: Uuid, nonce: &[u8]) -> Result<(), PushError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "DELETE FROM push_subscriptions WHERE profile_id = ?1 AND device_id = ?2 AND nonce = ?3",
            profile,
            device,
            nonce
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.settled(profile, device);
        Ok(())
    }

    /// `profile` checked in on `device`, with `session` where it was
    /// that profile's own sign-in there: what came before isn't told, and
    /// its subscription now ends with that session.
    pub async fn checked_in(&self, profile: Uuid, device: Uuid, session: Option<Uuid>) -> Result<(), PushError> {
        // Most check-ins are of profiles with no subscription there: read
        // first, so they take no write.
        if !self.subscribed(profile, device).await? {
            return Ok(());
        }
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE push_subscriptions SET seen = ?3,
                 session_id = IFNULL((SELECT id FROM sessions WHERE id = ?4), session_id)
             WHERE profile_id = ?1 AND device_id = ?2",
            profile,
            device,
            now,
            session
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Nothing is due for `profile` on `device`: tries of a push that
    /// didn't go are forgotten, so the next message has all its own.
    pub fn settled(&self, profile: Uuid, device: Uuid) {
        self.retries().remove(&(profile, device));
    }

    /// Whether `profile` has a subscription on `device`.
    pub async fn subscribed(&self, profile: Uuid, device: Uuid) -> Result<bool, PushError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM push_subscriptions WHERE profile_id = ?1 AND device_id = ?2"#,
            profile,
            device
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .is_some())
    }

    /// Every subscription, with what its device was last told; but those
    /// whose session has ended and not yet gone (its row goes at a later
    /// sign-in), as a browser no one is signed in on is told nothing.
    pub async fn all(&self) -> Result<Vec<Subscribed>, PushError> {
        let (idle_since, began_after) = self.sessions_from();
        Ok(sqlx::query!(
            r#"SELECT p.profile_id AS "profile!: Uuid", p.device_id AS "device!: Uuid", p.seen,
                      p.ready_told, p.failed_told, p.sent, p.nudged
               FROM push_subscriptions p
               WHERE p.downloads AND (p.session_id IS NULL OR EXISTS (SELECT 1 FROM sessions s WHERE s.id = p.session_id
                   AND s.last_used >= ?1 AND s.created >= ?2))
               ORDER BY p.profile_id, p.device_id"#,
            idle_since,
            began_after
        )
        .fetch_all(self.inner.db.read())
        .await?
        .into_iter()
        .map(|r| Subscribed {
            profile: r.profile,
            device: r.device,
            seen: r.seen,
            told: crate::Told { ready: r.ready_told, failed: r.failed_told, sent: r.sent, nudged: r.nudged },
        })
        .collect())
    }

    /// Keeps what `profile`'s `device` was told.
    pub async fn told(&self, profile: Uuid, device: Uuid, told: crate::Told) -> Result<(), PushError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE push_subscriptions SET ready_told = ?3, failed_told = ?4, sent = ?5, nudged = ?6
             WHERE profile_id = ?1 AND device_id = ?2",
            profile,
            device,
            told.ready,
            told.failed,
            told.sent,
            told.nudged
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Waiting polls do not spend the profile's hourly allowance.
    pub fn waiting_to_retry(&self, profile: Uuid, device: Uuid) -> bool {
        let now = self.now();
        self.retries().get(&(profile, device)).is_some_and(|(_, next)| *next > now)
    }

    /// Pushes `message` (JSON, encrypted for the browser alone) to
    /// `profile`'s subscription on `device`. A subscription the push
    /// service says is gone is dropped; a push that fails is tried again
    /// later (the caller sends it again), and given up after [`TRIES`].
    pub async fn send(&self, profile: Uuid, device: Uuid, message: &serde_json::Value) -> Result<Sent, PushError> {
        let key = (profile, device);
        let now = self.now();
        if self.waiting_to_retry(profile, device) {
            return Ok(Sent::NotYet);
        }
        let sent = self.try_send(profile, device, message, None).await;
        let mut retries = self.retries();
        let sent = match sent {
            Err(err @ (PushError::NotFound | PushError::Endpoint | PushError::Keys | PushError::LimitReached)) => {
                return Err(err);
            }
            // The same message is too long every time: given up at once.
            Err(PushError::TooLong) => {
                retries.remove(&key);
                return Ok(Sent::Failed { why: PushError::TooLong.to_string(), gave_up: true });
            }
            // The server's own fault (its database, its key): backed off as
            // a refusal is, but never given up, as it isn't the device's.
            Err(err) => {
                retries.entry(key).or_insert((0, 0)).1 = now.saturating_add(RETRY_AFTER);
                return Err(err);
            }
            sent => sent,
        };
        match sent {
            Ok(Sent::Failed { why, .. }) => {
                let tries = retries.entry(key).or_insert((0, 0));
                tries.0 += 1;
                tries.1 = now.saturating_add(RETRY_AFTER);
                let gave_up = tries.0 >= TRIES;
                if gave_up {
                    retries.remove(&key);
                }
                Ok(Sent::Failed { why, gave_up })
            }
            sent => {
                retries.remove(&key);
                sent
            }
        }
    }

    fn open_subscription(&self, profile: Uuid, device: Uuid, nonce: Vec<u8>, sealed: Vec<u8>) -> Option<Subscription> {
        let plain = self.inner.seal.open(&bound_to(profile, device), &Sealed { nonce, sealed })?;
        serde_json::from_slice(&plain).ok()
    }

    fn retries(&self) -> std::sync::MutexGuard<'_, HashMap<(Uuid, Uuid), (u32, i64)>> {
        self.inner.retries.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Stories have durable retry state of their own. Check the exact
    /// queued delivery again while reading the subscription.
    pub async fn send_story(
        &self,
        delivery: &crate::delivery::Delivery,
        message: &serde_json::Value,
    ) -> Result<Sent, PushError> {
        self.try_send(delivery.profile, delivery.device, message, Some(delivery.story.id)).await
    }

    /// Whether the browser subscribed as `profile` on `device` is being used
    /// by another profile now: its session has switched since.
    pub async fn used_by_another(&self, profile: Uuid, device: Uuid) -> Result<bool, PushError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM push_subscriptions p JOIN sessions s ON s.id = p.session_id
               WHERE p.profile_id = ?1 AND p.device_id = ?2 AND s.profile_id <> p.profile_id"#,
            profile,
            device
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .is_some())
    }

    async fn try_send(
        &self,
        profile: Uuid,
        device: Uuid,
        message: &serde_json::Value,
        story: Option<i64>,
    ) -> Result<Sent, PushError> {
        // The message's tag names its topic: a newer one of the same tag
        // replaces one still waiting at the push service, as it does on
        // the device, and never another story or another profile's. Hashed:
        // push services aren't told it.
        let topic = self.inner.topics.topic(message["tag"].as_str().unwrap_or_default().as_bytes());
        let body = serde_json::to_vec(message).unwrap_or_default();
        if body.len() > MESSAGE_AT_MOST {
            return Err(PushError::TooLong);
        }
        let (idle, began) = self.sessions_from();
        let row = sqlx::query!(
            "SELECT s.nonce,s.sealed FROM push_subscriptions s JOIN profiles p ON p.id=s.profile_id
             JOIN accounts a ON a.id=p.account_id WHERE s.profile_id=?1 AND s.device_id=?2 AND NOT a.disabled
             AND (s.session_id IS NULL OR EXISTS (SELECT 1 FROM sessions WHERE id=s.session_id AND last_used>=?3 AND created>=?4))
             AND (?5 IS NULL OR EXISTS (SELECT 1 FROM notification_push q WHERE q.story=?5 AND q.profile=?1 AND q.device=?2))",
            profile,
            device,idle,began,story
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(PushError::NotFound)?;
        // One sealed with another secret.key can't be sent to: dropped,
        // for the browser to subscribe again.
        let nonce = row.nonce.clone();
        let Some(subscription) = self.open_subscription(profile, device, row.nonce, row.sealed) else {
            self.drop_sent_to(profile, device, &nonce).await?;
            return Ok(Sent::Gone);
        };
        // Checked again: the known hosts may have changed since.
        let checked = match subscription.check(&self.inner.hosts) {
            Ok(checked) => checked,
            Err(PushError::Endpoint | PushError::Keys) => {
                self.drop_sent_to(profile, device, &nonce).await?;
                return Ok(Sent::Gone);
            }
            Err(err) => return Err(err),
        };
        let vapid = self.vapid().await?;
        let authorization = self.authorization(vapid, &checked.endpoint);
        // RFC 8291's encryption, with a key pair of its own each time.
        let encrypted = match web_push_native::encrypt(body, &checked.public, &checked.auth) {
            Ok(encrypted) => encrypted,
            Err(err) => {
                return Ok(Sent::Failed { why: format!("the message can't be encrypted: {err}"), gave_up: false });
            }
        };
        let headers = vec![
            ("authorization", authorization),
            ("ttl", KEPT_FOR.as_secs().to_string()),
            ("urgency", "normal".to_owned()),
            ("topic", topic),
            ("content-encoding", "aes128gcm".to_owned()),
            ("content-type", "application/octet-stream".to_owned()),
        ];
        match self.inner.transport.post(&checked.endpoint, headers, encrypted).await {
            Ok(200..=202) => Ok(Sent::Delivered),
            Ok(404 | 410) => {
                self.drop_sent_to(profile, device, &nonce).await?;
                Ok(Sent::Gone)
            }
            Ok(status) => Ok(Sent::Failed { why: format!("the push service answered {status}"), gave_up: false }),
            Err(why) => Ok(Sent::Failed { why, gave_up: false }),
        }
    }

    /// The `Authorization` header naming the server to `endpoint`'s push
    /// service (RFC 8292): a JWT signed with ES256, and the public key.
    fn authorization(&self, vapid: &Vapid, endpoint: &Url) -> String {
        let expires = self.now() / 1000 + i64::try_from(SIGNED_FOR.as_secs()).unwrap_or(0);
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = serde_json::json!({
            "aud": endpoint.origin().ascii_serialization(),
            "exp": expires,
            "sub": CONTACT,
        });
        let claims = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signed = format!("{header}.{claims}");
        let signature: Signature = vapid.signing.sign(signed.as_bytes());
        let token = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
        format!("vapid t={token}, k={}", URL_SAFE_NO_PAD.encode(&vapid.public))
    }
}

/// What a subscription is sealed to: its profile and device, so it can't
/// be moved to another and still open.
fn bound_to(profile: Uuid, device: Uuid) -> Vec<u8> {
    let mut aad = Vec::with_capacity(32);
    aad.extend_from_slice(profile.as_bytes());
    aad.extend_from_slice(device.as_bytes());
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_push_services_hosts_are_taken() {
        let hosts = Hosts::known();
        assert!(hosts.allows("fcm.googleapis.com"));
        assert!(hosts.allows("web.push.apple.com"));
        assert!(hosts.allows("wns2-par02p.notify.windows.com"));
        assert!(!hosts.allows("notify.windows.com.evil.example"));
        assert!(!hosts.allows("evilnotify.windows.com"));
        assert!(!hosts.allows("localhost"));
        let sub = |endpoint: &str| Subscription {
            endpoint: endpoint.into(),
            p256dh: "BLn9b-VR0ca83knDNZ32dCHGyjJp-1riX9ZTN40MqV8K_LpQmLqxC_DoHvqvFXO_nGdAB4W9dogZb_sM-uV4JbY".into(),
            auth: "_ordMnz7uTCmrpBTeUV4Bw".into(),
        };
        assert!(sub("https://fcm.googleapis.com/fcm/send/abc").check(&hosts).is_ok());
        for refused in [
            "http://fcm.googleapis.com/fcm/send/abc",
            "https://fcm.googleapis.com:8443/abc",
            "https://user:pw@fcm.googleapis.com/abc",
            "https://127.0.0.1/abc",
            "https://example.com/abc",
        ] {
            assert!(matches!(sub(refused).check(&hosts), Err(PushError::Endpoint)), "{refused}");
        }
        let mut bad = sub("https://fcm.googleapis.com/fcm/send/abc");
        bad.auth = "AAAA".into();
        assert!(matches!(bad.check(&hosts), Err(PushError::Keys)));
    }
}
