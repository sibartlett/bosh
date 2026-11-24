//! The open connections: each opened from its saved settings with what the
//! server lends it, its health checked on a schedule and kept on the
//! [`HealthBoard`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use context::Context;
use db::Db;
use jobs::{Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use crate::budget::Budget;
use crate::health::{Health, HealthBoard, Reason};
use crate::outside::{OutsideClient, OutsideError, Reach};
use crate::registry::Registry;
use crate::secrets::SecretKey;
use crate::store::{Store, StoreError};
use crate::{CacheDir, Connection, ConnectionContext, LanguageTag, Log, OpenError, Summary};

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
}

struct Inner {
    context: Context,
    registry: Registry,
    store: Store,
    board: HealthBoard,
    /// The data folder's `cache/connections`: each connection has a
    /// folder in it.
    cache: PathBuf,
    language: LanguageTag,
    open: Mutex<HashMap<Uuid, Live>>,
}

/// The open connections. Cheap to clone.
#[derive(Clone)]
pub struct Connections {
    inner: Arc<Inner>,
}

impl Connections {
    pub fn new(context: Context, db: Db, registry: Registry, key: SecretKey, cache: PathBuf) -> Self {
        let store = Store::new(db, context.clone(), Arc::new(key));
        Self {
            inner: Arc::new(Inner {
                context,
                registry,
                store,
                board: HealthBoard::new(),
                cache,
                language: LanguageTag::default(),
                open: Mutex::default(),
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

    fn open_map(&self) -> MutexGuard<'_, HashMap<Uuid, Live>> {
        self.inner.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now_ms(&self) -> i64 {
        let since = self.inner.context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default();
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    }

    fn offline(&self, id: Uuid, reason: Reason) {
        self.inner.board.set(id, Health::offline(reason), self.now_ms());
    }

    /// The open connection `id`, if it is.
    pub fn get(&self, id: Uuid) -> Option<Arc<dyn Connection>> {
        self.open_map().get(&id).map(|live| live.connection.clone())
    }

    /// Opens saved connection `id` (again, if it was open), and says what
    /// it found. A connection that can't open is offline, with why.
    pub async fn open(&self, id: Uuid) -> Result<Summary, OpenFailed> {
        let loaded = match self.inner.store.load(id).await {
            Ok(Some(loaded)) => loaded,
            Ok(None) => return Err(OpenFailed::NotFound),
            Err(err @ StoreError::Unreadable(_)) => {
                self.offline(id, Reason::new("secrets_unreadable"));
                return Err(err.into());
            }
            Err(err) => return Err(err.into()),
        };
        let (info, config, secrets) = loaded;
        let Some(integration) = self.inner.registry.get(&info.integration).cloned() else {
            self.offline(id, Reason::new("integration_missing").with("integration", info.integration.clone()));
            return Err(OpenFailed::UnknownIntegration(info.integration));
        };
        // An address that can't be looked up yet reaches the least.
        let reach = match integration.address(&config, &secrets) {
            Some(url) => Reach::of(&url).await.unwrap_or(Reach::Public),
            None => Reach::Public,
        };
        let context = self.inner.context.clone();
        let budget = Budget::new(context.clone(), integration.limits());
        let redactor = secrets.redactor();
        let http = OutsideClient::new(context, reach, budget.clone(), redactor.clone())?;
        let cx = ConnectionContext {
            id,
            roles: info.roles.clone(),
            http,
            budget: budget.clone(),
            cache_dir: CacheDir::new(self.inner.cache.join(id.to_string())),
            log: Log::new(id, integration.id(), redactor),
            language: self.inner.language.clone(),
        };
        let opened = match integration.open(cx, config, secrets).await {
            Ok(opened) => opened,
            Err(err) => {
                self.offline(id, err.reason.clone());
                return Err(err.into());
            }
        };
        let previous = self.open_map().insert(id, Live { connection: opened.connection, budget });
        if let Some(previous) = previous {
            previous.connection.close().await;
        }
        self.inner.board.set(id, Health::Online, self.now_ms());
        Ok(opened.summary)
    }

    /// Opens every saved connection; those that can't open are offline.
    pub async fn open_all(&self) -> Result<(), StoreError> {
        for info in self.inner.store.list().await? {
            if let Err(err) = self.open(info.id).await {
                tracing::warn!(connection = %info.id, integration = info.integration, "can't open the connection: {err}");
            }
        }
        Ok(())
    }

    /// Closes connection `id`, if it's open (its settings changed, or it's
    /// being removed).
    pub async fn close(&self, id: Uuid) {
        let live = self.open_map().remove(&id);
        if let Some(live) = live {
            live.connection.close().await;
        }
        self.inner.board.remove(id);
    }

    /// Closes every connection, at a stop.
    pub async fn close_all(&self) {
        let open: Vec<Live> = self.open_map().drain().map(|(_, live)| live).collect();
        futures_util::future::join_all(open.iter().map(|live| live.connection.close())).await;
    }

    /// Checks every open connection's health, and records it.
    pub async fn check_health(&self) {
        let open: Vec<(Uuid, Arc<dyn Connection>, Budget)> =
            self.open_map().iter().map(|(id, live)| (*id, live.connection.clone(), live.budget.clone())).collect();
        let checks = open.into_iter().map(|(id, connection, budget)| async move {
            let health = match tokio::time::timeout(HEALTH_CHECK_WAIT, connection.health()).await {
                Ok(Health::Online) => match budget.degraded() {
                    Some(reason) => Health::Degraded { reason },
                    None => Health::Online,
                },
                Ok(health) => health,
                Err(_) => Health::offline(Reason::new("not_answering")),
            };
            (id, health)
        });
        for (id, health) in futures_util::future::join_all(checks).await {
            // One closed while it was checked has no health.
            if self.open_map().contains_key(&id) {
                self.inner.board.set(id, health, self.now_ms());
            }
        }
    }

    /// The health check's handler and schedule, for the job queue.
    pub fn health_check(&self) -> (Arc<dyn Handler>, Schedule) {
        let schedule = Schedule {
            name: HEALTH_CHECK.to_owned(),
            every: HEALTH_CHECK_EVERY,
            kind: HEALTH_CHECK,
            subject: String::new(),
            class: Class::Upkeep,
        };
        (Arc::new(HealthCheck(self.clone())), schedule)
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
