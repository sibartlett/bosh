//! Automation's rules above the roles
//! ([automation.md](../../../specs/automation.md)): requests, the wants they
//! make and their progress through Radarr and Sonarr
//! ([`Automation`]), and those services' webhooks ([`Hooks`]), which only
//! prompt a read of their APIs.
//!
//! The catalog stores wants and requests; this part decides them: what a
//! request asks of which connection, what's unmonitored or taken out when
//! one is removed, and what each want's state is by what Radarr or Sonarr
//! says.

mod hooks;
mod reads;
mod requests;
mod titles;

use std::sync::{Arc, Mutex};

use catalog::Catalog;
use context::Context;
use db::{Db, DbError};
use integrations::Connections;
use tokio::sync::broadcast;
use uuid::Uuid;

pub use hooks::{HookError, Hooks, KEY_LENGTH};
pub use reads::Timings;
pub use requests::{Ask, Asker, EpisodesAsked, RequestError, Requested, SEASONS_AT_MOST};

#[derive(Debug, thiserror::Error)]
pub enum AutomationError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Catalog(#[from] catalog::CatalogError),
    #[error("the connections can't be read: {0}")]
    Connections(String),
    #[error("Radarr or Sonarr: {0}")]
    Fulfiller(String),
}

impl From<sqlx::Error> for AutomationError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

impl From<integrations::StoreError> for AutomationError {
    fn from(err: integrations::StoreError) -> Self {
        Self::Connections(err.to_string())
    }
}

impl From<automation_api::FulfillerError> for AutomationError {
    fn from(err: automation_api::FulfillerError) -> Self {
        Self::Fulfiller(err.to_string())
    }
}

/// A want that changed, for the event stream (`want_changed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WantChange {
    pub want: Uuid,
    /// Nil for a fulfiller's want taken away.
    pub work: Uuid,
    pub library: Uuid,
    /// Its state, or `removed`.
    pub state: String,
    /// Who asked for it: the event goes to them and to administrators.
    pub profiles: Vec<Uuid>,
}

/// Requests and their wants through Radarr and Sonarr. Cheap to clone.
#[derive(Clone)]
pub struct Automation {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    db: Db,
    catalog: Catalog,
    connections: Connections,
    jobs: Option<jobs::Jobs>,
    hooks: Hooks,
    timings: Timings,
    changes: broadcast::Sender<WantChange>,
    pacer: Mutex<reads::Pacer>,
}

impl Automation {
    /// Automation over `connections`' Radarr and Sonarr, prompted by
    /// `hooks`; `jobs` scans libraries as their files arrive.
    pub fn new(
        context: Context,
        db: Db,
        catalog: Catalog,
        connections: Connections,
        jobs: Option<jobs::Jobs>,
        hooks: Hooks,
        timings: Timings,
    ) -> Self {
        let (changes, _) = broadcast::channel(1024);
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                catalog,
                connections,
                jobs,
                hooks,
                timings,
                changes,
                pacer: Mutex::new(reads::Pacer::default()),
            }),
        }
    }

    /// Wants as they change.
    pub fn changes(&self) -> broadcast::Receiver<WantChange> {
        self.inner.changes.subscribe()
    }

    pub fn hooks(&self) -> &Hooks {
        &self.inner.hooks
    }
}
