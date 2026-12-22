//! The layer every integration shares
//! ([integrations.md](../../../specs/integrations.md)): what the server reads
//! from or drives outside itself is a *connection* of some *integration*,
//! doing one or more *roles*. This crate holds what they have in common:
//!
//! - the [`Integration`] and [`Connection`] traits, and the [`Registry`]
//!   integrations are compiled into;
//! - settings checked against each integration's schema, and secrets
//!   sealed apart with a key from `secret.key` ([`Store`]);
//! - each connection's [`Health`], checked on a schedule and sent on;
//! - each connection's request [`Budget`];
//! - [`OutsideClient`], the only way integrations make HTTP requests;
//! - [`Locator`], how a role says where others can read what it has.
//!
//! Each role's traits come in their own crates (`sources-api`, `live-api`…)
//! with the first integration that has the role. A connection hands each
//! out through [`Connection::role`], type-erased, since those crates build on
//! this one; each gives a typed accessor over it (`sources_api::source_of`).
//! The read proxy comes with the transcoder's use of it.

pub mod budget;
mod connections;
pub mod health;
mod locator;
pub mod outside;
mod registry;
pub mod secrets;
pub mod settings;
mod store;

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use schemars::Schema;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

pub use budget::{Budget, Limits, Permit, Priority};
pub use connections::{Connections, HEALTH_CHECK, HEALTH_CHECK_EVERY, HealthCheck, OpenFailed};
pub use health::{Health, HealthBoard, HealthChange, Reason};
pub use locator::Locator;
pub use outside::{Answer, Call, HeaderValue, Method, OutsideClient, OutsideError, Reach, StatusCode, Streamed};
pub use registry::{Registry, RegistryError};
pub use secrets::{Redactor, Secret, SecretKey, Secrets, Unreadable};
pub use settings::{Config, SettingsError};
pub use store::{Configured, ConnectionInfo, NAME_AT_MOST, Store, StoreError};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One kind of work a connection does, with its own traits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Source,
    LiveProvider,
    GuideSource,
    DownloadClient,
    Indexer,
    MetadataProvider,
    Fulfiller,
    SubtitleProvider,
    Notifier,
}

/// A key and values the server translates: what a "Test" found, or why a
/// connection couldn't open. Never text from the outside service as it is.
pub type Fact = Reason;

/// What "Test" shows: what the connection found ("1,240 channels, 3
/// connections, expires 2027-03-01"), in words the server translates.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub facts: Vec<Fact>,
}

/// A connection that opened, and what it found.
pub struct Opened {
    pub connection: std::sync::Arc<dyn Connection>,
    pub summary: Summary,
}

/// A connection couldn't open: why, in words the server translates.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the connection couldn't open ({})", .reason.key)]
pub struct OpenError {
    pub reason: Reason,
}

impl OpenError {
    pub fn new(reason: Reason) -> Self {
        Self { reason }
    }
}

/// A kind of integration: compiled in, registered once at start.
pub trait Integration: Send + Sync + 'static {
    /// "local", "xtream", "debrid.real_debrid", "server", "tmdb"…
    fn id(&self) -> &'static str;

    /// The roles its connections can take.
    fn roles(&self) -> &'static [Role];

    /// Its settings as JSON Schema: an object whose secret properties are
    /// marked `"writeOnly": true`. Each `title` and `description` is a key
    /// of the server's catalogs (`crates/i18n/locales`), never words: the
    /// API words them in the request's language as it serves the schema,
    /// and the web app draws the connection's form from that.
    fn config_schema(&self) -> Schema;

    /// Its connections' budget, before the service or the owner says
    /// otherwise.
    fn limits(&self) -> Limits {
        Limits::default()
    }

    /// The address a connection with these settings is set up with, if it
    /// has one: it decides what the connection may reach (a local address
    /// may reach the local network). None reaches only the internet.
    fn address(&self, config: &Config, secrets: &Secrets) -> Option<Url> {
        let _ = (config, secrets);
        None
    }

    /// The secrets this build carries for it, by name: a project key
    /// (scanning.md#project-keys), used when a connection has none of its
    /// own. Never their values.
    fn built_in_secrets(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// The secrets whose last four characters may be shown, so people can
    /// tell which key they set: only keys that are whole on their own,
    /// never a password or an address with one inside it.
    fn secrets_shown_by_ending(&self) -> &'static [&'static str] {
        &[]
    }

    /// Checks the settings and connects, without saving: also the "Test"
    /// button.
    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>>;
}

/// What a connection hands out for one of its roles: that role's crate
/// knows the type inside.
pub type RoleHandle = std::sync::Arc<dyn std::any::Any + Send + Sync>;

/// One open connection, and the roles it has.
pub trait Connection: Send + Sync {
    fn health(&self) -> BoxFuture<'_, Health>;

    /// What it does for `role`, if it takes it. Read through the role's own
    /// crate, never downcast elsewhere.
    fn role(&self, role: Role) -> Option<RoleHandle> {
        let _ = role;
        None
    }

    /// What its integration offers beyond its roles, for the API's own
    /// screens (Schedules Direct's lineups): read only through that
    /// integration's crate, never downcast elsewhere.
    fn controls(&self) -> Option<RoleHandle> {
        None
    }

    /// Called when its settings change or it's removed.
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
}

/// What the server lends every connection.
pub struct ConnectionContext {
    pub id: Uuid,
    /// The roles the owner turned on, of those its integration offers: a
    /// role not here returns nothing.
    pub roles: Vec<Role>,
    pub http: OutsideClient,
    pub budget: Budget,
    pub cache_dir: CacheDir,
    pub log: Log,
    pub language: LanguageTag,
}

/// A connection's own folder in the data folder's `cache/`, made when it's
/// first asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheDir(PathBuf);

impl CacheDir {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    /// The folder, made if it isn't there.
    pub async fn path(&self) -> std::io::Result<&Path> {
        tokio::fs::create_dir_all(&self.0).await?;
        Ok(&self.0)
    }
}

/// A language, as a BCP 47 tag: "en", "pt-BR".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageTag(pub String);

impl Default for LanguageTag {
    fn default() -> Self {
        Self("en".into())
    }
}

/// A connection's log: every line names the connection, with its secrets
/// taken out.
#[derive(Clone)]
pub struct Log {
    connection: Uuid,
    integration: &'static str,
    redactor: Redactor,
}

impl fmt::Debug for Log {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Log").field("connection", &self.connection).field("integration", &self.integration).finish()
    }
}

impl Log {
    pub fn new(connection: Uuid, integration: &'static str, redactor: Redactor) -> Self {
        Self { connection, integration, redactor }
    }

    /// `text` with the connection's secrets taken out.
    pub fn redact(&self, text: &str) -> String {
        self.redactor.redact(text)
    }

    pub fn debug(&self, message: &str) {
        tracing::debug!(connection = %self.connection, integration = self.integration, "{}", self.redact(message));
    }

    pub fn info(&self, message: &str) {
        tracing::info!(connection = %self.connection, integration = self.integration, "{}", self.redact(message));
    }

    pub fn warn(&self, message: &str) {
        tracing::warn!(connection = %self.connection, integration = self.integration, "{}", self.redact(message));
    }

    pub fn error(&self, message: &str) {
        tracing::error!(connection = %self.connection, integration = self.integration, "{}", self.redact(message));
    }
}
