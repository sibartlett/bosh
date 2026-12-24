//! Connections as saved: their settings as JSON, and their secrets sealed
//! apart, each bound to its connection and name. What's read back for
//! people says only which secrets are set. A connection the server's
//! environment sets ([`Configured`]) is never saved: it stands in for its
//! integration's saved ones, which come back once it's set there no more.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use context::Context;
use db::{Db, DbError};
use serde::Serialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::secrets::{Sealed, SecretKey, Secrets, Unreadable};
use crate::settings::{self, Config, SettingsError};
use crate::{Integration, Role};

/// The shortest secret whose last four characters are shown.
pub const ENDING_FROM: usize = 12;

/// The longest name a connection may have, in characters.
pub const NAME_AT_MOST: usize = 100;

/// A connection as people see it: never its secrets' values.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConnectionInfo {
    pub id: Uuid,
    pub integration: String,
    pub name: String,
    pub roles: Vec<Role>,
    /// Its settings that aren't secret.
    pub config: Map<String, Value>,
    /// The secrets it has saved, by name.
    pub secrets_set: Vec<String>,
    /// Milliseconds since 1970.
    pub created: i64,
    pub updated: i64,
    /// Set by the server's environment, which alone changes it.
    pub configured: bool,
}

impl ConnectionInfo {
    /// A connection opened without being saved ("Test" before adding).
    pub(crate) fn unsaved(id: Uuid, integration: &str, roles: Vec<Role>) -> Self {
        Self {
            id,
            integration: integration.to_owned(),
            name: integration.to_owned(),
            roles,
            config: Map::new(),
            secrets_set: Vec::new(),
            created: 0,
            updated: 0,
            configured: false,
        }
    }
}

/// A connection the server's environment sets, kept in memory alone.
#[derive(Debug, Clone)]
pub struct Configured {
    info: ConnectionInfo,
    secrets: Secrets,
}

impl Configured {
    /// `integration`'s one connection, with every role it has. `id` is the
    /// same at every start. `settings` is as it would be sent to be saved.
    pub fn new(integration: &dyn Integration, id: Uuid, settings: Value) -> Result<Self, SettingsError> {
        let (config, secrets) = settings::complete(&integration.config_schema(), settings)?;
        let info = ConnectionInfo {
            config: config.as_map().clone(),
            secrets_set: secrets.keys().cloned().collect(),
            configured: true,
            ..ConnectionInfo::unsaved(id, integration.id(), integration.roles().to_vec())
        };
        Ok(Self { info, secrets: Secrets::new(secrets) })
    }

    pub fn info(&self) -> &ConnectionInfo {
        &self.info
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error("a connection needs a name of 1 to {NAME_AT_MOST} characters")]
    Name,
    #[error("a connection needs at least one role")]
    NoRoles,
    #[error("the integration {integration:?} can't take the role {role:?}")]
    Role { integration: String, role: Role },
    #[error("a connection can't change its integration")]
    Integration,
    #[error("there's no such connection")]
    NotFound,
    #[error("the connection was saved since")]
    SavedSince,
    #[error("the server's environment sets the {0} connection")]
    Configured(String),
    #[error(transparent)]
    Unreadable(#[from] Unreadable),
    #[error("connection {0} is saved damaged: {1}")]
    Damaged(Uuid, String),
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for StoreError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

/// The saved connections, and those the environment sets. Cheap to clone.
#[derive(Clone)]
pub struct Store {
    db: Db,
    context: Context,
    key: Arc<SecretKey>,
    configured: Arc<[Configured]>,
}

struct Row {
    id: Uuid,
    integration: String,
    name: String,
    roles: String,
    config: String,
    created: i64,
    updated: i64,
}

fn check_name(name: &str) -> Result<String, StoreError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_AT_MOST {
        return Err(StoreError::Name);
    }
    Ok(name.to_owned())
}

fn check_roles(integration: &dyn Integration, roles: &[Role]) -> Result<Vec<Role>, StoreError> {
    let roles: BTreeSet<Role> = roles.iter().copied().collect();
    if roles.is_empty() {
        return Err(StoreError::NoRoles);
    }
    if let Some(&role) = roles.iter().find(|r| !integration.roles().contains(r)) {
        return Err(StoreError::Role { integration: integration.id().to_owned(), role });
    }
    Ok(roles.into_iter().collect())
}

fn json(value: &impl Serialize) -> String {
    // Roles and a JSON object always serialize.
    serde_json::to_string(value).unwrap_or_default()
}

impl Store {
    /// Bind a notifier credential to this connection and recipient.
    pub fn seal_target(&self, id: Uuid, owner: &str, value: &crate::Secret) -> Sealed {
        self.key.seal(self.context.random(), id, &format!("target:{owner}"), value)
    }
    pub fn open_target(&self, id: Uuid, owner: &str, value: &Sealed) -> Result<crate::Secret, Unreadable> {
        self.key.open(id, &format!("target:{owner}"), value)
    }

    pub fn new(db: Db, context: Context, key: Arc<SecretKey>) -> Self {
        Self { db, context, key, configured: Arc::default() }
    }

    /// With the connections the environment sets, one for each integration.
    pub fn with_configured(self, configured: Vec<Configured>) -> Self {
        Self { configured: configured.into(), ..self }
    }

    /// The connection of `integration` the environment sets, if it does.
    pub fn configured(&self, integration: &str) -> Option<&ConnectionInfo> {
        self.configured.iter().map(|c| &c.info).find(|info| info.integration == integration)
    }

    fn configured_by_id(&self, id: Uuid) -> Option<&Configured> {
        self.configured.iter().find(|c| c.info.id == id)
    }

    fn refuse_configured(&self, integration: &str) -> Result<(), StoreError> {
        match self.configured(integration) {
            Some(_) => Err(StoreError::Configured(integration.to_owned())),
            None => Ok(()),
        }
    }

    /// Saves a new connection of `integration`. `settings` is the JSON
    /// sent, secrets and all.
    pub async fn create(
        &self,
        integration: &dyn Integration,
        name: &str,
        roles: &[Role],
        settings: Value,
    ) -> Result<ConnectionInfo, StoreError> {
        self.refuse_configured(integration.id())?;
        let name = check_name(name)?;
        let roles = check_roles(integration, roles)?;
        let (config, secrets) = settings::complete(&integration.config_schema(), settings)?;

        let id = self.context.new_id();
        let now = self.context.now_ms();
        let (integration_id, roles_json, config_json) = (integration.id(), json(&roles), json(config.as_map()));
        let mut tx = self.db.write().await?;
        sqlx::query!(
            "INSERT INTO connections (id, integration, name, roles, config, created, updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            id,
            integration_id,
            name,
            roles_json,
            config_json,
            now,
        )
        .execute(&mut *tx)
        .await?;
        for (secret, value) in &secrets {
            let sealed = self.key.seal(self.context.random(), id, secret, value);
            sqlx::query!(
                "INSERT INTO connection_secrets (connection_id, name, nonce, sealed) VALUES (?1, ?2, ?3, ?4)",
                id,
                secret,
                sealed.nonce,
                sealed.sealed,
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(ConnectionInfo {
            id,
            integration: integration.id().to_owned(),
            name,
            roles,
            config: config.as_map().clone(),
            secrets_set: secrets.into_keys().collect(),
            created: now,
            updated: now,
            configured: false,
        })
    }

    /// Changes a connection. A secret not in `settings` keeps its saved
    /// value; one sent as null is removed.
    pub async fn update(
        &self,
        id: Uuid,
        integration: &dyn Integration,
        name: &str,
        roles: &[Role],
        settings: Value,
    ) -> Result<ConnectionInfo, StoreError> {
        self.write(id, integration, name, roles, settings, self.context.now_ms()).await
    }

    /// Puts a connection back as `before`, after a change that didn't open:
    /// nobody saved it since, so when it was last saved is as before too.
    pub(crate) async fn put_back(
        &self,
        integration: &dyn Integration,
        before: &ConnectionInfo,
        settings: Value,
    ) -> Result<ConnectionInfo, StoreError> {
        self.write(before.id, integration, &before.name, &before.roles, settings, before.updated).await
    }

    async fn write(
        &self,
        id: Uuid,
        integration: &dyn Integration,
        name: &str,
        roles: &[Role],
        settings: Value,
        updated: i64,
    ) -> Result<ConnectionInfo, StoreError> {
        self.refuse_configured(integration.id())?;
        let name = check_name(name)?;
        let roles = check_roles(integration, roles)?;
        let schema = integration.config_schema();
        let split = settings::split(&schema, settings)?;
        let (roles_json, config_json) = (json(&roles), json(split.config.as_map()));

        let mut tx = self.db.write().await?;
        let row =
            sqlx::query!("SELECT integration FROM connections WHERE id = ?1", id).fetch_optional(&mut *tx).await?;
        match row {
            None => return Err(StoreError::NotFound),
            Some(row) if row.integration != integration.id() => return Err(StoreError::Integration),
            Some(_) => {}
        }
        let existing: Vec<String> =
            sqlx::query_scalar!("SELECT name FROM connection_secrets WHERE connection_id = ?1", id)
                .fetch_all(&mut *tx)
                .await?;
        // A secret the schema no longer has is dropped with the rest.
        let known = settings::secret_names(&schema);
        let mut set: BTreeSet<String> = existing.iter().filter(|n| known.contains(*n)).cloned().collect();
        for (secret, value) in &split.secrets {
            match value {
                Some(_) => set.insert(secret.clone()),
                None => set.remove(secret),
            };
        }
        settings::require(&schema, |n| split.config.as_map().contains_key(n) || set.contains(n))?;

        sqlx::query!(
            "UPDATE connections SET name = ?2, roles = ?3, config = ?4, updated = ?5 WHERE id = ?1",
            id,
            name,
            roles_json,
            config_json,
            updated
        )
        .execute(&mut *tx)
        .await?;
        for secret in existing.iter().filter(|n| !known.contains(*n)) {
            sqlx::query!("DELETE FROM connection_secrets WHERE connection_id = ?1 AND name = ?2", id, secret)
                .execute(&mut *tx)
                .await?;
        }
        for (secret, value) in &split.secrets {
            match value {
                Some(value) => {
                    let sealed = self.key.seal(self.context.random(), id, secret, value);
                    sqlx::query!(
                        "INSERT INTO connection_secrets (connection_id, name, nonce, sealed) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT (connection_id, name) DO UPDATE SET nonce = excluded.nonce, sealed = excluded.sealed",
                        id,
                        secret,
                        sealed.nonce,
                        sealed.sealed,
                    )
                    .execute(&mut *tx)
                    .await?;
                }
                None => {
                    sqlx::query!("DELETE FROM connection_secrets WHERE connection_id = ?1 AND name = ?2", id, secret)
                        .execute(&mut *tx)
                        .await?;
                }
            }
        }
        tx.commit().await?;
        self.get(id).await?.ok_or(StoreError::NotFound)
    }

    /// None for one saved that the environment's stands in for.
    pub async fn get(&self, id: Uuid) -> Result<Option<ConnectionInfo>, StoreError> {
        if let Some(configured) = self.configured_by_id(id) {
            return Ok(Some(configured.info.clone()));
        }
        let row = sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", integration, name, roles, config, created, updated FROM connections WHERE id = ?1"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?;
        match row {
            Some(row) if self.configured(&row.integration).is_none() => Ok(Some(self.info(row).await?)),
            _ => Ok(None),
        }
    }

    /// For integrations with one connection, including those currently offline.
    pub async fn first_id(&self, integration: &str) -> Result<Option<Uuid>, StoreError> {
        if let Some(info) = self.configured(integration) {
            return Ok(Some(info.id));
        }
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id: Uuid" FROM connections WHERE integration = ?1 ORDER BY name, id LIMIT 1"#,
            integration
        )
        .fetch_optional(self.db.read())
        .await?)
    }

    pub async fn list(&self) -> Result<Vec<ConnectionInfo>, StoreError> {
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", integration, name, roles, config, created, updated FROM connections
               ORDER BY name, id"#
        )
        .fetch_all(self.db.read())
        .await?;
        let mut infos = Vec::with_capacity(rows.len());
        for row in rows {
            if self.configured(&row.integration).is_none() {
                infos.push(self.info(row).await?);
            }
        }
        infos.extend(self.configured.iter().map(|c| c.info.clone()));
        infos.sort_by(|a, b| (&a.name, a.id).cmp(&(&b.name, b.id)));
        Ok(infos)
    }

    /// Whether any connection has `role`: one read, without the
    /// connections' settings or secrets.
    pub async fn any_with_role(&self, role: Role) -> Result<bool, StoreError> {
        // It has every role its integration does, so one saved that it
        // stands in for never answers for a role it hasn't.
        if self.configured.iter().any(|c| c.info.roles.contains(&role)) {
            return Ok(true);
        }
        let role = serde_json::to_value(role).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        let found = sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM connections c
               WHERE EXISTS (SELECT 1 FROM json_each(c.roles) r WHERE r.value = ?1) LIMIT 1"#,
            role
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(found.is_some())
    }

    /// Removes a connection and its secrets. False if there was none.
    pub async fn delete(&self, id: Uuid) -> Result<bool, StoreError> {
        self.delete_as_saved(id, None).await
    }

    /// Removes a connection as `delete` does, though not one saved at
    /// another time than `updated`, where that's given.
    pub async fn delete_as_saved(&self, id: Uuid, updated: Option<i64>) -> Result<bool, StoreError> {
        if let Some(configured) = self.configured_by_id(id) {
            return Err(StoreError::Configured(configured.info.integration.clone()));
        }
        let mut tx = self.db.write().await?;
        if let Some(updated) = updated {
            let saved = sqlx::query_scalar!("SELECT updated FROM connections WHERE id = ?1", id)
                .fetch_optional(&mut *tx)
                .await?;
            if saved.is_some_and(|saved| saved != updated) {
                return Err(StoreError::SavedSince);
            }
        }
        sqlx::query!("DELETE FROM connection_secrets WHERE connection_id = ?1", id).execute(&mut *tx).await?;
        let done = sqlx::query!("DELETE FROM connections WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(done.rows_affected() > 0)
    }

    /// The last four characters of those of a connection's secrets named
    /// in `shown`, by name, so people can tell which they set; never more,
    /// and nothing of one shorter than [`ENDING_FROM`].
    pub async fn secret_endings(&self, id: Uuid, shown: &[&str]) -> Result<BTreeMap<String, String>, StoreError> {
        if shown.is_empty() {
            return Ok(BTreeMap::new());
        }
        let Some((_, _, secrets)) = self.load(id).await? else {
            return Ok(BTreeMap::new());
        };
        let names: Vec<String> = secrets.names().filter(|name| shown.contains(name)).map(str::to_owned).collect();
        Ok(names
            .into_iter()
            .filter_map(|name| {
                let value = secrets.get(&name)?.expose();
                let chars: Vec<char> = value.chars().collect();
                let ending: String = chars.get(chars.len().checked_sub(4)?..)?.iter().collect();
                (chars.len() >= ENDING_FROM).then_some((name, ending))
            })
            .collect())
    }

    /// A connection with its settings and its secrets opened, to open it.
    pub(crate) async fn load(&self, id: Uuid) -> Result<Option<(ConnectionInfo, Config, Secrets)>, StoreError> {
        if let Some(Configured { info, secrets }) = self.configured_by_id(id) {
            return Ok(Some((info.clone(), Config::new(info.config.clone()), secrets.clone())));
        }
        let Some(info) = self.get(id).await? else {
            return Ok(None);
        };
        let rows = sqlx::query!("SELECT name, nonce, sealed FROM connection_secrets WHERE connection_id = ?1", id)
            .fetch_all(self.db.read())
            .await?;
        let mut secrets = BTreeMap::new();
        for row in rows {
            let sealed = Sealed { nonce: row.nonce, sealed: row.sealed };
            let value = self.key.open(id, &row.name, &sealed)?;
            secrets.insert(row.name, value);
        }
        let config = Config::new(info.config.clone());
        Ok(Some((info, config, Secrets::new(secrets))))
    }

    async fn info(&self, row: Row) -> Result<ConnectionInfo, StoreError> {
        let roles = serde_json::from_str(&row.roles).map_err(|err| StoreError::Damaged(row.id, err.to_string()))?;
        let config = match serde_json::from_str(&row.config) {
            Ok(Value::Object(config)) => config,
            Ok(_) => return Err(StoreError::Damaged(row.id, "its settings aren't an object".into())),
            Err(err) => return Err(StoreError::Damaged(row.id, err.to_string())),
        };
        let secrets_set =
            sqlx::query_scalar!("SELECT name FROM connection_secrets WHERE connection_id = ?1 ORDER BY name", row.id)
                .fetch_all(self.db.read())
                .await?;
        Ok(ConnectionInfo {
            id: row.id,
            integration: row.integration,
            name: row.name,
            roles,
            config,
            secrets_set,
            created: row.created,
            updated: row.updated,
            configured: false,
        })
    }
}
