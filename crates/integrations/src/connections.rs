//! The open connections: each opened from its saved settings with what the
//! server lends it, its health checked on a schedule and kept on the
//! [`HealthBoard`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use context::Context;
use db::Db;
use jobs::{Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use crate::budget::Budget;
use crate::health::{Health, HealthBoard, Reason};
use crate::outside::{OutsideClient, OutsideError, Reach, with_lookup_reason};
use crate::registry::Registry;
use crate::secrets::SecretKey;
use crate::settings;
use crate::store::{Configured, ConnectionInfo, Store, StoreError};
use crate::{CacheDir, Config, Connection, ConnectionContext, LanguageTag, Log, OpenError, Secrets, Summary};

/// The job kind that checks every open connection's health.
pub const HEALTH_CHECK: &str = "integrations.health";
pub const HEALTH_CHECK_EVERY: Duration = Duration::from_secs(5 * 60);
/// How long one connection's health check may take before it counts as
/// offline.
const HEALTH_CHECK_WAIT: Duration = Duration::from_secs(30);

/// A connection couldn't be opened.
#[derive(Debug, thiserror::Error)]
pub enum OpenFailed {
    #[error("there's no such connection")]
    NotFound,
    #[error("the integration {0:?} isn't in this version of Bosh")]
    UnknownIntegration(String),
    #[error("the server is stopping")]
    Stopping,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Open(#[from] OpenError),
    #[error(transparent)]
    Outside(#[from] OutsideError),
}

struct Live {
    connection: Arc<dyn Connection>,
    budget: Budget,
    /// The settings it opened with, so a change put back knows whether
    /// what's open already has them.
    config: Config,
    secrets: Secrets,
    /// The addresses it may reach, from the address it was set up with.
    reach: Reach,
}

#[derive(Default)]
struct State {
    open: HashMap<Uuid, Live>,
    /// Saved connections that couldn't open: each health check tries them
    /// again.
    failed: HashSet<Uuid>,
    /// The server is stopping: nothing more opens.
    closing: bool,
    /// The order of opens and closes: each takes the next number as it
    /// starts.
    started: u64,
    /// Per connection, the number of the open or close that last decided
    /// it. An open that ends after a later one decided is let go, so one
    /// that started before (with settings since changed, perhaps) never
    /// overtakes one that started after. Kept only while an open that
    /// started before it is still going: one missing was decided before
    /// every open still going started.
    decided: HashMap<Uuid, u64>,
    /// The opens still going, by number: how many have each (one, but
    /// counted all the same).
    going: BTreeMap<u64, usize>,
}

impl State {
    /// Numbers an open or close that decides at once.
    fn start(&mut self) -> u64 {
        self.started += 1;
        self.started
    }

    /// Numbers an open that decides when it ends, which it says with
    /// [`State::end`].
    fn begin(&mut self) -> u64 {
        let turn = self.start();
        *self.going.entry(turn).or_default() += 1;
        turn
    }

    /// Open `turn` has ended.
    fn end(&mut self, turn: u64) {
        if let Some(count) = self.going.get_mut(&turn) {
            *count -= 1;
            if *count == 0 {
                self.going.remove(&turn);
            }
        }
        self.forget();
    }

    /// Lets go of what decided before every open still going started:
    /// nothing is left to overtake it.
    fn forget(&mut self) {
        match self.going.keys().next().copied() {
            Some(oldest) => self.decided.retain(|_, decided| *decided >= oldest),
            None => self.decided.clear(),
        }
    }

    /// Whether the open or close numbered `turn` may decide connection
    /// `id`; it then has.
    fn decide(&mut self, id: Uuid, turn: u64) -> bool {
        let decided = self.decided.entry(id).or_default();
        if *decided > turn {
            return false;
        }
        *decided = turn;
        true
    }
}

/// What a failed open does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OnFailure {
    /// Decides the connection: closes what's open, and it's offline with
    /// why.
    Close,
    /// Decides nothing: what's open stays open, and one that isn't shows
    /// why it still isn't. The health check's retry, or a test of one the
    /// environment sets, which a moment's failure mustn't let close what
    /// another open opened, nor hold back one still opening.
    Retry,
    /// Decides nothing, and changes nothing: a change that's put back.
    Keep,
}

/// A connection's saved settings, as it opens with them.
type Saved = (ConnectionInfo, Config, Secrets);

struct Inner {
    context: Context,
    registry: Registry,
    store: Store,
    board: HealthBoard,
    /// The data folder's `cache/connections`: each connection has a
    /// folder in it.
    cache: PathBuf,
    language: LanguageTag,
    state: Mutex<State>,
    /// One change at a time, saved, opened and put back whole, so a change
    /// that's put back never puts back over another.
    changing: tokio::sync::Mutex<()>,
}

/// The open connections. Cheap to clone.
#[derive(Clone)]
pub struct Connections {
    inner: Arc<Inner>,
}

/// An open still going, numbered: it has ended when this is dropped,
/// however it ends.
struct Going {
    inner: Arc<Inner>,
    turn: u64,
}

impl Drop for Going {
    fn drop(&mut self) {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner).end(self.turn);
    }
}

/// Why a connection couldn't open, and the reason its health shows.
type Failure = Box<(OpenFailed, Reason)>;

fn open_failure(reason: Reason) -> Failure {
    failure(OpenError::new(reason.clone()).into(), reason)
}

fn failure(err: OpenFailed, reason: Reason) -> Failure {
    Box::new((err, reason))
}

impl Connections {
    pub fn new(context: Context, db: Db, registry: Registry, key: SecretKey, cache: PathBuf) -> Self {
        Self::with_configured(context, db, registry, key, cache, Vec::new())
    }

    /// With the connections the server's environment sets, which stand in
    /// for those saved of the same integrations.
    pub fn with_configured(
        context: Context,
        db: Db,
        registry: Registry,
        key: SecretKey,
        cache: PathBuf,
        configured: Vec<Configured>,
    ) -> Self {
        let store = Store::new(db, context.clone(), Arc::new(key)).with_configured(configured);
        Self {
            inner: Arc::new(Inner {
                context,
                registry,
                store,
                board: HealthBoard::new(),
                cache,
                language: LanguageTag::default(),
                state: Mutex::default(),
                changing: tokio::sync::Mutex::new(()),
            }),
        }
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn registry(&self) -> &Registry {
        &self.inner.registry
    }

    pub fn health(&self) -> &HealthBoard {
        &self.inner.board
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Numbers an open that starts now.
    fn begin(&self) -> Going {
        let turn = self.state().begin();
        Going { inner: self.inner.clone(), turn }
    }

    /// The open connection `id`, if it is.
    pub fn get(&self, id: Uuid) -> Option<Arc<dyn Connection>> {
        self.state().open.get(&id).map(|live| live.connection.clone())
    }

    /// Opens saved connection `id` (again, if it was open), and says what
    /// it found. A connection that can't open is closed and offline, with
    /// why, and tried again at each health check.
    pub async fn open(&self, id: Uuid) -> Result<Summary, OpenFailed> {
        self.open_as(id, self.begin(), None, OnFailure::Close).await
    }

    /// Opens connection `id` as the open `going`, from `saved` or
    /// else what's saved now. One that opened after a later one decided
    /// is closed, and says what it found unless the connection has been
    /// removed meanwhile. A failure decides only with [`OnFailure::Close`].
    async fn open_as(
        &self,
        id: Uuid,
        going: Going,
        saved: Option<Saved>,
        on_failure: OnFailure,
    ) -> Result<Summary, OpenFailed> {
        self.open_inner(id, going.turn, saved, on_failure).await.map_err(|failed| failed.0)
    }

    /// [`Connections::open_as`], with the reason a failure shows.
    async fn open_inner(
        &self,
        id: Uuid,
        turn: u64,
        saved: Option<Saved>,
        on_failure: OnFailure,
    ) -> Result<Summary, Failure> {
        if self.state().closing {
            return Err(failure(OpenFailed::Stopping, Reason::new("stopping")));
        }
        let connected = match saved {
            Some(saved) => self.connect_with(id, saved).await,
            None => self.connect(id).await,
        };
        match connected {
            Ok((live, summary)) => {
                // Err: the server began stopping while it opened, or a later
                // open decided it.
                let added = {
                    let mut state = self.state();
                    if state.closing || !state.decide(id, turn) {
                        Err(live)
                    } else {
                        state.failed.remove(&id);
                        let previous = state.open.insert(id, live);
                        self.inner.board.set(id, Health::Online, self.inner.context.now_ms());
                        Ok(previous)
                    }
                };
                match added {
                    Ok(previous) => {
                        if let Some(previous) = previous {
                            previous.connection.close().await;
                        }
                        Ok(summary)
                    }
                    Err(live) => {
                        live.connection.close().await;
                        // Let go for a later one: what that decided.
                        let state = self.state();
                        if state.closing {
                            return Err(failure(OpenFailed::Stopping, Reason::new("stopping")));
                        }
                        if state.open.contains_key(&id) {
                            return Ok(summary);
                        }
                        match self.inner.board.get(id) {
                            Some(Health::Offline { reason, .. }) => Err(open_failure(reason)),
                            _ => Err(failure(OpenFailed::NotFound, Reason::new("not_found"))),
                        }
                    }
                }
            }
            Err(failed) => {
                let (err, reason) = *failed;
                let gone = matches!(err, OpenFailed::NotFound);
                if on_failure == OnFailure::Keep && !gone {
                    return Err(failure(err, reason));
                }
                if on_failure == OnFailure::Retry && !gone {
                    // Why it still isn't open, unless a later open said.
                    let state = self.state();
                    let latest = state.decided.get(&id).is_none_or(|decided| *decided <= turn);
                    if latest && !state.closing && !state.open.contains_key(&id) && state.failed.contains(&id) {
                        self.inner.board.set(id, Health::offline(reason.clone()), self.inner.context.now_ms());
                    }
                    return Err(failure(err, reason));
                }
                // What was open had the settings before; it's closed, not
                // left working behind an offline board.
                let previous = {
                    let mut state = self.state();
                    if !state.decide(id, turn) {
                        return Err(failure(err, reason));
                    }
                    let previous = state.open.remove(&id);
                    if gone {
                        state.failed.remove(&id);
                        self.inner.board.remove(id);
                    } else {
                        state.failed.insert(id);
                        self.inner.board.set(id, Health::offline(reason.clone()), self.inner.context.now_ms());
                    }
                    previous
                };
                if let Some(previous) = previous {
                    previous.connection.close().await;
                }
                Err(failure(err, reason))
            }
        }
    }

    /// Changes saved connection `id`'s name and settings, and opens it with
    /// them, as "Test" does. A setting not in `settings` keeps its value;
    /// one sent as null is removed. One that doesn't open goes back to what
    /// it had, and the answer says why: what was open with those stays
    /// open, and one that wasn't is opened again in the background, so the
    /// answer waits on one open, never two. An open that starts after it,
    /// by another change or the health check, isn't overtaken by it. One the
    /// environment sets only opens again, with no change to make: one that
    /// doesn't stays open if it was, and shows why if it wasn't.
    pub async fn change(
        &self,
        id: Uuid,
        name: Option<&str>,
        settings: serde_json::Value,
    ) -> Result<(ConnectionInfo, Summary), OpenFailed> {
        let _one = self.inner.changing.lock().await;
        let Some((before, config, secrets)) = self.inner.store.load(id).await? else {
            return Err(OpenFailed::NotFound);
        };
        if before.configured && name.is_none() && settings == serde_json::json!({}) {
            // Nothing's saved, so there's nothing to put back: what's open,
            // or opening, has these settings.
            let summary = self.open_as(id, self.begin(), None, OnFailure::Retry).await?;
            return Ok((before, summary));
        }
        // What's open with the settings before, if anything.
        let was_open = self.get(id);
        let Some(integration) = self.inner.registry.get(&before.integration).cloned() else {
            return Err(OpenFailed::UnknownIntegration(before.integration));
        };
        let name = name.unwrap_or(&before.name);
        let schema = integration.config_schema();
        let secret_names = settings::secret_names(&schema);
        // A setting the integration no longer has is let go, where its
        // settings are only those it names.
        let known = settings::is_closed(&schema).then(|| settings::property_names(&schema));
        let mut config = config.as_map().clone();
        if let Some(known) = &known {
            config.retain(|key, _| known.contains(key));
        }
        // What isn't sent stays: the saved settings, with what's sent over
        // them. Secrets not sent stay as the store keeps them.
        let settings = match settings {
            serde_json::Value::Object(sent) => {
                let mut merged = config.clone();
                for (key, value) in sent {
                    if value.is_null() && !secret_names.contains(&key) {
                        merged.remove(&key);
                    } else {
                        merged.insert(key, value);
                    }
                }
                serde_json::Value::Object(merged)
            }
            other => other,
        };
        let info = match self.inner.store.update(id, integration.as_ref(), name, &before.roles, settings).await {
            Ok(info) => info,
            // Removed meanwhile.
            Err(StoreError::NotFound) => return Err(OpenFailed::NotFound),
            Err(err) => return Err(err.into()),
        };
        let going = self.begin();
        match self.open_inner(id, going.turn, None, OnFailure::Keep).await {
            Ok(summary) => Ok((info, summary)),
            Err(failed) => {
                let (err, reason) = *failed;
                let mut old = config;
                for secret in secret_names {
                    let value = secrets.get(&secret).map_or(serde_json::Value::Null, |s| s.expose().into());
                    old.insert(secret, value);
                }
                let store = &self.inner.store;
                // Whether what's open, if anything, is what was open before.
                let as_before = |now: Option<Arc<dyn Connection>>| match (now, &was_open) {
                    (Some(now), Some(was)) => Arc::ptr_eq(&now, was),
                    (now, was) => now.is_none() && was.is_none(),
                };
                match store.update(id, integration.as_ref(), &before.name, &before.roles, old.into()).await {
                    // Gone, or what was open with them still is: nothing to
                    // open again.
                    Ok(_) if matches!(err, OpenFailed::NotFound) || (was_open.is_some() && as_before(self.get(id))) => {
                    }
                    Ok(_) => {
                        // Numbered and read while this change holds the
                        // others back, so it opens what was put back, and
                        // every open after this one comes after it. One
                        // that can't be read waits for the health check.
                        let going = self.begin();
                        match store.load(id).await {
                            // What's open opened with what was put back (a
                            // retry, meanwhile): nothing to open again. It
                            // still decides, so an open that started before
                            // with the settings put back from is let go.
                            Ok(Some(saved)) if self.opened_with(id, &saved) => {
                                self.state().decide(id, going.turn);
                            }
                            Ok(Some(saved)) => {
                                let connections = self.clone();
                                tokio::spawn(async move {
                                    let opened = connections.open_as(id, going, Some(saved), OnFailure::Close).await;
                                    if let Err(again) = opened {
                                        tracing::warn!(connection = %id, "a connection put back as it was doesn't open: {again}");
                                    }
                                });
                            }
                            Ok(None) => {}
                            Err(failed) => {
                                tracing::warn!(connection = %id, "a connection put back can't be read to open again: {failed}");
                            }
                        }
                    }
                    Err(StoreError::NotFound) => {}
                    Err(failed) => {
                        // Saved, it may be, with what doesn't open: what was
                        // open before is closed and offline, as at a start,
                        // not left open as it was. One opened meanwhile
                        // opened with what's saved, and stays.
                        tracing::error!(connection = %id, "a connection can't be put back as it was: {failed}");
                        if as_before(self.get(id)) {
                            self.fail(id, reason).await;
                        }
                    }
                }
                Err(err)
            }
        }
    }

    /// Closes connection `id` and shows it offline with `reason`, tried
    /// again at each health check; every open started before is let go.
    async fn fail(&self, id: Uuid, reason: Reason) {
        let previous = {
            let mut state = self.state();
            if state.closing {
                return;
            }
            let turn = state.start();
            state.decide(id, turn);
            state.forget();
            state.failed.insert(id);
            self.inner.board.set(id, Health::offline(reason), self.inner.context.now_ms());
            state.open.remove(&id)
        };
        if let Some(previous) = previous {
            previous.connection.close().await;
        }
    }

    /// Whether connection `id` is open with the settings in `saved`.
    fn opened_with(&self, id: Uuid, (_, config, secrets): &Saved) -> bool {
        self.state().open.get(&id).is_some_and(|live| live.config == *config && live.secrets == *secrets)
    }

    /// Opens connection `id` from its saved settings; or why it can't.
    async fn connect(&self, id: Uuid) -> Result<(Live, Summary), Failure> {
        let saved = match self.inner.store.load(id).await {
            Ok(Some(loaded)) => loaded,
            Ok(None) => return Err(failure(OpenFailed::NotFound, Reason::new("not_found"))),
            Err(err @ StoreError::Unreadable(_)) => return Err(failure(err.into(), Reason::new("secrets_unreadable"))),
            Err(err) => return Err(failure(err.into(), Reason::new("not_readable"))),
        };
        self.connect_with(id, saved).await
    }

    /// Opens connection `id` with `saved`; or why it can't.
    async fn connect_with(&self, id: Uuid, (info, config, secrets): Saved) -> Result<(Live, Summary), Failure> {
        let Some(integration) = self.inner.registry.get(&info.integration).cloned() else {
            let reason = Reason::new("integration_missing").with("integration", info.integration.clone());
            return Err(failure(OpenFailed::UnknownIntegration(info.integration), reason));
        };
        // An address not found yet is tried again later, never guessed.
        let reach = match integration.address(&config, &secrets) {
            Some(url) => Reach::of(&url)
                .await
                .map_err(|err| open_failure(Reason::new(err.lookup_reason().unwrap_or("address_not_found"))))?,
            None => Reach::Public,
        };
        let context = self.inner.context.clone();
        let budget = Budget::new(context.clone(), integration.limits());
        // A "slow down" shows at once, not at the next check.
        let (board, clock) = (self.inner.board.clone(), context.clone());
        budget.on_slow_down(Arc::new(move |reason| board.rate_limited(id, reason, clock.now_ms())));
        let redactor = secrets.redactor();
        let http = OutsideClient::new(context, reach, budget.clone(), redactor.clone())
            .map_err(|err| failure(err.into(), Reason::new("cant_connect")))?;
        let cx = ConnectionContext {
            id,
            roles: info.roles.clone(),
            http,
            budget: budget.clone(),
            cache_dir: CacheDir::new(self.inner.cache.join(id.to_string())),
            log: Log::new(id, integration.id(), redactor),
            language: self.inner.language.clone(),
        };
        let opened_with = (config.clone(), secrets.clone());
        let (result, lookup) = with_lookup_reason(integration.open(cx, config, secrets)).await;
        match result {
            Ok(opened) => {
                let (config, secrets) = opened_with;
                Ok((Live { connection: opened.connection, budget, config, secrets, reach }, opened.summary))
            }
            Err(err) => Err(open_failure(with_lookup(err.reason, lookup))),
        }
    }

    /// Opens a connection of `integration` with `settings` without saving
    /// it, says what it found, and closes it again: "Test" before a
    /// connection is added. With `saved`, the settings are that saved
    /// connection's with `settings` over them, as [`Connections::change`]
    /// takes them, its secrets kept where none is sent: "Test" while one is
    /// edited. Its roles are all its integration offers.
    pub async fn test(
        &self,
        integration: &str,
        saved: Option<Uuid>,
        settings: serde_json::Value,
    ) -> Result<Summary, OpenFailed> {
        let (summary, ()) = self.test_reading(integration, saved, settings, |_| std::future::ready(())).await?;
        Ok(summary)
    }

    /// [`Connections::test`], with what `read` finds in the connection
    /// while it's open.
    pub async fn test_reading<F: Future>(
        &self,
        integration: &str,
        saved: Option<Uuid>,
        settings: serde_json::Value,
        read: impl FnOnce(Arc<dyn Connection>) -> F,
    ) -> Result<(Summary, F::Output), OpenFailed> {
        let Some(integration) = self.inner.registry.get(integration).cloned() else {
            return Err(OpenFailed::UnknownIntegration(integration.to_owned()));
        };
        let schema = integration.config_schema();
        let split = settings::split(&schema, settings).map_err(StoreError::Settings)?;
        let (mut config, mut secrets) = (split.config.as_map().clone(), BTreeMap::new());
        if let Some(id) = saved {
            let Some((info, before, kept)) = self.inner.store.load(id).await? else {
                return Err(OpenFailed::NotFound);
            };
            if info.integration != integration.id() {
                return Err(OpenFailed::NotFound);
            }
            let mut merged = before.as_map().clone();
            merged.extend(config);
            config = merged;
            for name in kept.names() {
                if let Some(secret) = kept.get(name) {
                    secrets.insert(name.to_owned(), secret.clone());
                }
            }
        }
        config.retain(|_, value| !value.is_null());
        for (name, secret) in split.secrets {
            match secret {
                Some(secret) => secrets.insert(name, secret),
                None => secrets.remove(&name),
            };
        }
        settings::require(&schema, |name| config.contains_key(name) || secrets.contains_key(name))
            .map_err(StoreError::Settings)?;
        let id = self.inner.context.new_id();
        let info = ConnectionInfo::unsaved(id, integration.id(), integration.roles().to_vec());
        let tested = match self.connect_with(id, (info, Config::new(config), Secrets::new(secrets))).await {
            Ok((live, summary)) => {
                let found = read(live.connection.clone()).await;
                live.connection.close().await;
                Ok((summary, found))
            }
            Err(failed) => Err(failed.0),
        };
        // Its cache, made for a connection that's never saved, goes with it.
        let _ = tokio::fs::remove_dir_all(self.inner.cache.join(id.to_string())).await;
        tested
    }

    /// Saves a connection for each integration whose key this build
    /// carries (scanning.md#project-keys) and that has none yet, so it works
    /// without being set up; opened with the rest. The ids of those saved.
    pub async fn add_built_in(&self) -> Result<Vec<Uuid>, StoreError> {
        let saved = self.inner.store.list().await?;
        let mut added = Vec::new();
        for integration in self.inner.registry.all() {
            if integration.built_in_secrets().is_empty() || saved.iter().any(|c| c.integration == integration.id()) {
                continue;
            }
            let store = &self.inner.store;
            let info = store
                .create(integration.as_ref(), integration.id(), integration.roles(), serde_json::json!({}))
                .await?;
            added.push(info.id);
        }
        Ok(added)
    }

    /// Opens every saved connection; those that can't open are offline.
    pub async fn open_all(&self) -> Result<(), StoreError> {
        for info in self.inner.store.list().await? {
            match self.open(info.id).await {
                Ok(_) => {}
                Err(OpenFailed::Stopping) => return Ok(()),
                Err(err) => {
                    tracing::warn!(connection = %info.id, integration = info.integration, "can't open the connection: {err}")
                }
            }
        }
        Ok(())
    }

    /// Closes connection `id`, if it's open (its settings changed, or it's
    /// being removed). It has no health after.
    pub async fn close(&self, id: Uuid) {
        let live = {
            let mut state = self.state();
            // An open still going when it closed stays closed.
            let turn = state.start();
            state.decide(id, turn);
            state.forget();
            state.failed.remove(&id);
            let live = state.open.remove(&id);
            self.inner.board.remove(id);
            live
        };
        if let Some(live) = live {
            live.connection.close().await;
        }
    }

    /// The addresses open connection `id` may reach: an address it hands on
    /// (a playlist's guide) is reached no further.
    pub fn reach(&self, id: Uuid) -> Option<Reach> {
        self.state().open.get(&id).map(|live| live.reach)
    }

    /// Removes connection `id`'s cache folder: once it's deleted and closed,
    /// what it kept there (a guide's copy, say) is no one's.
    pub async fn remove_cache(&self, id: Uuid) {
        match tokio::fs::remove_dir_all(self.inner.cache.join(id.to_string())).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => tracing::warn!(connection = %id, "a removed connection's cache stays: {err}"),
        }
    }

    /// Closes every connection, at a stop; none opens after.
    pub async fn close_all(&self) {
        let open: Vec<Live> = {
            let mut state = self.state();
            state.closing = true;
            state.failed.clear();
            state.open.drain().map(|(_, live)| live).collect()
        };
        futures_util::future::join_all(open.iter().map(|live| live.connection.close())).await;
    }

    /// Tries again the connections that couldn't open, then checks every
    /// open one's health, and records it.
    pub async fn check_health(&self) {
        crate::outside::recheck_dns().await;
        let failed: Vec<Uuid> = self.state().failed.iter().copied().collect();
        for id in failed {
            if let Err(err) = self.open_as(id, self.begin(), None, OnFailure::Retry).await {
                tracing::debug!(connection = %id, "still can't open the connection: {err}");
            }
        }

        let open: Vec<(Uuid, Arc<dyn Connection>)> =
            self.state().open.iter().map(|(id, live)| (*id, live.connection.clone())).collect();
        let checks = open.into_iter().map(|(id, connection)| async move {
            let health = match tokio::time::timeout(HEALTH_CHECK_WAIT, with_lookup_reason(connection.health())).await {
                Ok((Health::Offline { reason, .. }, lookup)) => Health::offline(with_lookup(reason, lookup)),
                Ok((health, _)) => health,
                Err(_) => Health::offline(Reason::new("not_answering")),
            };
            (id, connection, health)
        });
        for (id, connection, health) in futures_util::future::join_all(checks).await {
            self.report_health(id, &connection, health);
        }
    }

    /// Records what a check or a call found: one online but waiting after a
    /// "slow down" is degraded. Ignores a result that arrived after
    /// disconnection or replacement.
    pub fn report_health(&self, id: Uuid, connection: &Arc<dyn Connection>, health: Health) {
        let state = self.state();
        let Some(live) = state.open.get(&id).filter(|live| Arc::ptr_eq(&live.connection, connection)) else { return };
        let health = match (health, live.budget.degraded()) {
            (Health::Online, Some(reason)) => Health::Degraded { reason },
            (health, _) => health,
        };
        self.inner.board.set(id, health, self.inner.context.now_ms());
    }

    /// The health check's handler and schedule, for the job queue.
    pub fn health_check(&self) -> (Arc<dyn Handler>, Schedule) {
        let schedule = Schedule {
            name: HEALTH_CHECK.to_owned(),
            every: HEALTH_CHECK_EVERY,
            kind: HEALTH_CHECK,
            subject: String::new(),
            class: Class::Upkeep,
            check: true,
        };
        (Arc::new(HealthCheck(self.clone())), schedule)
    }
}

/// `reason`, or why a name wasn't found when it only says the service
/// can't be reached. One that says more (a refused key) stays.
fn with_lookup(reason: Reason, lookup: Option<&'static str>) -> Reason {
    match lookup {
        Some(key) if reason.key == "cant_connect" => Reason::new(key),
        _ => reason,
    }
}

/// Checks every open connection's health.
pub struct HealthCheck(Connections);

impl Handler for HealthCheck {
    fn kind(&self) -> &'static str {
        HEALTH_CHECK
    }

    fn run<'a>(&'a self, _job: JobCx) -> jobs::BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            self.0.check_health().await;
            Ok(Done::Finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_explains_only_a_service_that_cant_be_reached() {
        let says = |key: &str| with_lookup(Reason::new(key), Some("dns_down")).key;
        assert_eq!(says("cant_connect"), "dns_down");
        assert_eq!(says("fulfiller.key_refused"), "fulfiller.key_refused");
        assert_eq!(with_lookup(Reason::new("cant_connect"), None).key, "cant_connect");
    }

    #[test]
    fn what_decided_is_let_go_once_no_open_started_before_it() {
        let mut state = State::default();
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        // Connections opened and removed, many times over, with nothing
        // else going: nothing is kept.
        for _ in 0..100 {
            let turn = state.begin();
            assert!(state.decide(a, turn));
            state.end(turn);
            let turn = state.start();
            state.decide(a, turn);
            state.forget();
        }
        assert!(state.decided.is_empty());

        // An open still going keeps what decided after it started, so it
        // can't overtake that.
        let early = state.begin();
        let close = state.start();
        state.decide(a, close);
        state.forget();
        let later = state.begin();
        assert!(state.decide(b, later));
        state.end(later);
        assert!(!state.decide(a, early), "a close after it decided");
        assert_eq!(state.decided.len(), 2);
        state.end(early);
        assert!(state.decided.is_empty());
        assert!(state.going.is_empty());
    }
}
