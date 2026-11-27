//! The `schedulesdirect` integration
//! ([live.md](../../../specs/live.md#schedules-direct)): Schedules Direct's
//! JSON service (version 20141201), a `GuideSource` for antenna, cable and
//! satellite lineups.
//!
//! A connection holds the owner's Schedules Direct user name and password,
//! both secrets. The service takes the password's SHA-1, never the
//! password: only the hash is kept once the connection opens, and neither
//! is ever logged. The token the service gives for them lasts a day; it's
//! kept for each connection across its opens, and renewed as it expires,
//! so the server signs in once a day, well inside the service's limit
//! (100 a day). After the service refuses the account, it isn't asked
//! again for some hours, whatever reopens the connection.
//!
//! The lineups chosen are kept on the Schedules Direct account itself:
//! found by country and postal code, added and removed from the server
//! ([`Lineups`], through [`lineups_of`]). Their stations are the guide's
//! channels, with their call signs and numbers, for `live` to match to a
//! tuner's channels ([`live_api::match_channel`]).
//!
//! Programs are fetched by the days that changed: the service gives each
//! station's day a hash, and only days whose hash differs from the one
//! kept are fetched again, then only the programs whose own hash changed
//! ([`guide`]). What was fetched is kept in the connection's cache folder.
//!
//! Requests go through the connection's budget, at most
//! [`REQUESTS_A_DAY`] a day. The service's errors become the connection's
//! health: a lapsed, locked or refused account shows offline, and the
//! guide runs out after the days it has.

mod client;
#[cfg(feature = "test-util")]
pub mod fake;
mod guide;
mod lineups;
mod wire;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use context::Context;
use integrations::{
    BoxFuture, Config, Connection, ConnectionContext, Fact, Health, Integration, Limits, OpenError, Opened, Reason,
    Role, RoleHandle, Secrets, Summary,
};
use schemars::Schema;
use serde::Deserialize;
use url::Url;
use uuid::Uuid;

use crate::client::{Account, Client, SdError, now_ms, password_hash};
pub use crate::lineups::{
    AccountLineup, Country, Expiry, Headend, HeadendLineup, LineupChange, Lineups, LineupsError, Status, lineups_of,
};

/// Where Schedules Direct's JSON service is.
pub const API: &str = "https://json.schedulesdirect.org/20141201/";
/// The secret that holds the owner's user name.
pub const USERNAME: &str = "username";
/// The secret that holds the owner's password.
pub const PASSWORD: &str = "password";
/// The requests a connection makes in a day, at most. A day's fetch of
/// four lineups' programs takes a few dozen; the service blocks clients
/// that ask too often.
pub const REQUESTS_A_DAY: u32 = 1_000;
/// The account's status is asked again no sooner than this: the service
/// asks clients not to look more often than hourly.
const STATUS_EVERY_MS: i64 = 60 * 60 * 1000;
/// An account that ends within this long shows as degraded.
const EXPIRING_WITHIN_MS: i64 = 14 * 24 * 60 * 60 * 1000;

/// The `schedulesdirect` integration.
pub struct SchedulesDirect {
    context: Context,
    /// Another address than the service's own ([`API`]): a test's.
    api: Option<Url>,
    limits: Limits,
    /// Each connection's account, by connection, kept across its opens.
    accounts: Mutex<HashMap<Uuid, Arc<Account>>>,
}

impl SchedulesDirect {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            api: None,
            limits: Limits { per_window: REQUESTS_A_DAY, window: Duration::from_secs(24 * 60 * 60), at_once: 2 },
            accounts: Mutex::new(HashMap::new()),
        }
    }

    /// The service at another address: for tests, with [`fake`] standing
    /// in.
    pub fn at(context: Context, api: Url) -> Self {
        Self { api: Some(api), ..Self::new(context) }
    }

    /// Other limits than the service's: for tests of the budget.
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    fn account(&self, connection: Uuid) -> Arc<Account> {
        self.accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(connection)
            .or_insert_with(|| Arc::new(Account::new()))
            .clone()
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {}

impl Integration for SchedulesDirect {
    fn id(&self) -> &'static str {
        "schedulesdirect"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::GuideSource]
    }

    /// The user name and password, both secrets. Titles and descriptions
    /// are keys of the server's catalogs.
    fn config_schema(&self) -> Schema {
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                USERNAME: {
                    "type": "string",
                    "title": "connections.integrations.schedulesdirect.username",
                    "writeOnly": true,
                },
                PASSWORD: {
                    "type": "string",
                    "title": "connections.integrations.schedulesdirect.password",
                    "description": "connections.integrations.schedulesdirect.passwordHelp",
                    "writeOnly": true,
                },
            },
        });
        match schema {
            serde_json::Value::Object(map) => Schema::from(map),
            _ => Schema::default(),
        }
    }

    fn limits(&self) -> Limits {
        self.limits
    }

    fn address(&self, _config: &Config, _secrets: &Secrets) -> Option<Url> {
        self.api.clone()
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            config.parse::<Settings>().map_err(|_| OpenError::new(Reason::new("settings_invalid")))?;
            // The user name is trimmed; the password is hashed as it was
            // entered, spaces and all.
            let username = secrets.get(USERNAME).map(|s| s.expose().trim()).filter(|s| !s.is_empty());
            let password = secrets.get(PASSWORD).map(|s| s.expose()).filter(|s| !s.is_empty());
            let (Some(username), Some(password)) = (username, password) else {
                return Err(OpenError::new(Reason::new("schedulesdirect.no_account")));
            };
            let api = match &self.api {
                Some(api) => api.clone(),
                None => Url::parse(API).map_err(|_| OpenError::new(Reason::new("cant_connect")))?,
            };
            let account = self.account(cx.id);
            let session = account.session(username, password_hash(password));
            let client = Arc::new(Client { http: cx.http, api, context: self.context.clone(), account, session });
            let lineups = Arc::new(Lineups::new(client.clone(), cx.cache_dir.clone(), cx.log.clone()));

            // Opening asks for the account's status, so "Test" says at
            // once whether the service takes it. A lapsed account opens,
            // so the guide it has keeps being served; its health says so.
            // So does one whose service can't be reached just now, when it
            // has a guide kept.
            let mut facts = Vec::new();
            match lineups.status(true).await {
                Ok(status) => {
                    let now = now_ms(&self.context);
                    facts.push(Fact::new("schedulesdirect.lineups").with("count", status.lineups.len().to_string()));
                    if !status.lapsed(now) {
                        match lineups.read_stations().await {
                            Ok(stations) => facts
                                .push(Fact::new("schedulesdirect.stations").with("count", stations.len().to_string())),
                            Err(err) => cx.log.info(&format!("Schedules Direct's stations can't be read: {err}")),
                        }
                    }
                    match (&status.expires, status.lapsed(now)) {
                        (Some(expires), false) => {
                            facts.push(Fact::new("schedulesdirect.active_until").with("date", expires.date.clone()));
                        }
                        (Some(expires), true) => {
                            facts.push(Fact::new("schedulesdirect.lapsed").with("date", expires.date.clone()));
                        }
                        (None, _) => {}
                    }
                }
                Err(err @ (SdError::Busy(_) | SdError::Unavailable(_))) if guide::kept_any(&cx.cache_dir).await => {
                    cx.log.info(&format!("Schedules Direct can't be reached, so the guide kept is served: {err}"));
                    facts.push(err.reason());
                }
                Err(err) => {
                    cx.log.info(&format!("Schedules Direct didn't open: {err}"));
                    return Err(OpenError::new(err.reason()));
                }
            }
            let guide = Arc::new(guide::Guide::new(lineups.clone(), cx.cache_dir, cx.log));
            let connection = SdConnection { lineups, guide, roles: cx.roles, context: self.context.clone() };
            Ok(Opened { connection: Arc::new(connection), summary: Summary { facts } })
        })
    }
}

struct SdConnection {
    lineups: Arc<Lineups>,
    guide: Arc<guide::Guide>,
    roles: Vec<Role>,
    context: Context,
}

impl Connection for SdConnection {
    /// Offline while the service refuses the account, it lapsed, or the
    /// service is offline; degraded while it's busy or the account ends
    /// within two weeks. The status is asked for at most hourly.
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move {
            let now = now_ms(&self.context);
            let status = match self.lineups.status(false).await {
                Ok(status) => status,
                Err(SdError::Busy(reason)) if reason.key == "schedulesdirect.busy" => {
                    return Health::Degraded { reason };
                }
                Err(err) => return Health::offline(err.reason()),
            };
            if let Some(expires) = status.expires.as_ref().filter(|e| e.at_ms <= now) {
                return Health::offline(Reason::new("schedulesdirect.lapsed").with("date", expires.date.clone()));
            }
            if !status.online {
                return Health::offline(Reason::new("schedulesdirect.service_offline"));
            }
            if let Some(expires) = status.expires.as_ref().filter(|e| e.at_ms - now <= EXPIRING_WITHIN_MS) {
                return Health::Degraded {
                    reason: Reason::new("schedulesdirect.expiring").with("date", expires.date.clone()),
                };
            }
            Health::Online
        })
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::GuideSource && self.roles.contains(&role))
            .then(|| live_api::guide_source_handle(self.guide.clone()))
    }

    fn controls(&self) -> Option<RoleHandle> {
        Some(lineups::handle(self.lineups.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_secrets_are_marked() {
        let sd = SchedulesDirect::new(Context::system());
        let names = integrations::settings::secret_names(&sd.config_schema());
        assert!(names.contains(USERNAME) && names.contains(PASSWORD));
    }
}
