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
mod rescans;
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
pub use requests::{Ask, Asker, EpisodesAsked, Place, RequestError, Requested, SEASONS_AT_MOST};
pub use rescans::RESCAN_AT_MOST;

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
    /// Nil for a request that left by itself, told of by its title.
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
    /// By connection, wants whose file was seen there and their library's
    /// scan asked for since, with when the file was first seen: one asked
    /// for before the file moved in is asked for again, and one the scans
    /// haven't found a while after is noted (`not_found`).
    filed: Mutex<std::collections::HashMap<Uuid, std::collections::HashMap<Uuid, i64>>>,
    /// By work, held while a request of it is made or removed: each counts
    /// the others before it changes Radarr or Sonarr.
    asking: Mutex<std::collections::HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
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
                filed: Mutex::new(std::collections::HashMap::new()),
                asking: Mutex::new(std::collections::HashMap::new()),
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

    /// Holds `key` for a request made or removed: one at a time for each
    /// work (a movie or show), and for each connection while it's sent
    /// to (always taken after the work's), while others go on.
    pub(crate) async fn hold(&self, key: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut asking = self.inner.asking.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            asking.retain(|_, held| Arc::strong_count(held) > 1);
            asking.entry(key).or_default().clone()
        };
        lock.lock_owned().await
    }

    /// The connection's fulfiller, if it's open.
    pub fn open_fulfiller(&self, connection: Uuid) -> Option<Arc<dyn automation_api::Fulfiller>> {
        self.inner.connections.get(connection).as_deref().and_then(automation_api::fulfiller_of)
    }

    /// Tells the event stream `request` left by itself: once, by its title,
    /// as it may have no want left, or none its profile sees.
    pub(crate) fn tell_left(&self, request: &catalog::RequestRow) {
        self.tell_removed(&[(Uuid::nil(), request.work)], request.library, vec![request.profile]);
    }

    /// Tells the event stream `wants` (each with its work) in `library` are
    /// gone for `profiles`; a fulfiller's wants, which no one asked for, to
    /// administrators alone.
    pub(crate) fn tell_removed(&self, wants: &[(Uuid, Uuid)], library: Uuid, profiles: Vec<Uuid>) {
        for (want, work) in wants {
            let _ = self.inner.changes.send(WantChange {
                want: *want,
                work: *work,
                library,
                state: "removed".into(),
                profiles: profiles.clone(),
            });
        }
    }
}

/// The kind of library a fulfiller's titles go to.
pub fn library_kind(kind: automation_api::Kind) -> &'static str {
    match kind {
        automation_api::Kind::Movies => "movies",
        automation_api::Kind::Shows => "shows",
    }
}
