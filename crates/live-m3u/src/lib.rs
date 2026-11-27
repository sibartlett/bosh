//! The `m3u` integration ([live.md](../../../specs/live.md#providers)): a
//! `LiveProvider` from an IPTV playlist, by its address (a secret, as it
//! holds credentials) or a file on this computer. Its connection limit is
//! the administrator's to set; the guide its header names is offered as an
//! `xmltv` connection by `live`.
//!
//! The playlist is read again at each refresh. Its streams' addresses stay
//! in memory, never stored: a feed's id is a hash of what it's known by.
//! Streams, like the playlist, are fetched through the connection's own
//! client, so a playlist set up with a public address can't point its
//! streams or logos at the local network.

mod playlist;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use integrations::{
    BoxFuture, Call, Config, Connection, ConnectionContext, Fact, Health, Integration, Limits, OpenError, Opened,
    OutsideClient, Reason, Role, RoleHandle, Secrets, Summary,
};
use live_api::http::{InUse, fetch_logo, tune_address, unavailable};
use live_api::{
    ConnectionStatus, Feed, FeedId, LiveCapabilities, LiveError, LiveProvider, PLAYLIST_AT_MOST, Quality, Tuned,
    is_divider, quality_in,
};
use reqwest::header::{HeaderValue, USER_AGENT};
use schemars::Schema;
use serde::Deserialize;
use url::Url;

pub use playlist::{Entry, Playlist, parse};

/// The secret that holds a playlist's address.
pub const ADDRESS: &str = "address";
/// The setting that names a playlist's file.
pub const FILE: &str = "file";
/// How long a playlist may take to come.
const PLAYLIST_WAIT: Duration = Duration::from_secs(120);

/// The `m3u` integration.
#[derive(Debug, Clone, Default)]
pub struct M3u;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {
    file: Option<String>,
}

/// Where a playlist is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Origin {
    Address(Url),
    File(std::path::PathBuf),
}

fn web_address(text: &str) -> Option<Url> {
    let url = Url::parse(text.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

fn origin(config: &Config, secrets: &Secrets) -> Result<Origin, &'static str> {
    let settings: Settings = config.parse().map_err(|_| "settings_invalid")?;
    let address = secrets.get(ADDRESS).map(|a| a.expose().trim().to_owned()).filter(|a| !a.is_empty());
    let file = settings.file.map(|f| f.trim().to_owned()).filter(|f| !f.is_empty());
    match (address, file) {
        (Some(address), None) => web_address(&address).map(Origin::Address).ok_or("live.address_not_web"),
        (None, Some(file)) => live_api::local_file(&file).map(Origin::File).ok_or("live.file_elsewhere"),
        _ => Err("live.address_or_file"),
    }
}

impl Integration for M3u {
    fn id(&self) -> &'static str {
        "m3u"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::LiveProvider]
    }

    fn config_schema(&self) -> Schema {
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                ADDRESS: {
                    "type": "string",
                    "title": "connections.integrations.m3u.address",
                    "description": "connections.integrations.m3u.addressHelp",
                    "writeOnly": true,
                },
                FILE: {
                    "type": "string",
                    "title": "connections.integrations.m3u.file",
                    "description": "connections.integrations.m3u.fileHelp",
                },
            },
        });
        match schema {
            serde_json::Value::Object(map) => Schema::from(map),
            _ => Schema::default(),
        }
    }

    /// Logos come many at once as a lineup is first shown.
    fn limits(&self) -> Limits {
        Limits { per_window: 20, window: Duration::from_secs(1), at_once: 6 }
    }

    fn address(&self, _config: &Config, secrets: &Secrets) -> Option<Url> {
        secrets.get(ADDRESS).and_then(|a| web_address(a.expose()))
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let origin = origin(&config, &secrets).map_err(|key| OpenError::new(Reason::new(key)))?;
            let provider = Arc::new(Provider::new(origin, cx.http));
            let playlist = match provider.read().await {
                Ok(playlist) => playlist,
                Err(err) => {
                    cx.log.info(&format!("the playlist didn't open: {err}"));
                    return Err(OpenError::new(Reason::new(reason_of(&err))));
                }
            };
            let summary = Summary { facts: vec![lineup_fact(playlist.entries.iter().map(|e| e.group.as_deref()))] };
            Ok(Opened { connection: Arc::new(M3uConnection { provider, roles: cx.roles }), summary })
        })
    }
}

/// What a lineup holds, for "Test": `live.lineup`, with its `channels` and
/// `groups` counted, so a large one is known before it's added.
pub fn lineup_fact<'a>(groups: impl Iterator<Item = Option<&'a str>>) -> Fact {
    let mut channels = 0usize;
    let mut names = std::collections::HashSet::new();
    for group in groups {
        channels += 1;
        if let Some(group) = group {
            names.insert(group);
        }
    }
    Fact::new("live.lineup").with("channels", channels.to_string()).with("groups", names.len().to_string())
}

/// What a provider's failure to open is, as a reason's key.
fn reason_of(err: &LiveError) -> &'static str {
    match err {
        LiveError::NotFound => "live.not_found",
        LiveError::Refused => "live.refused",
        LiveError::TooLarge => "live.too_large",
        LiveError::Malformed(_) => "live.not_a_playlist",
        _ => "cant_connect",
    }
}

struct M3uConnection {
    provider: Arc<Provider>,
    roles: Vec<Role>,
}

impl Connection for M3uConnection {
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(std::future::ready(Health::Online))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::LiveProvider && self.roles.contains(&role))
            .then(|| live_api::provider_handle(self.provider.clone()))
    }
}

/// How a feed is tuned: its address, and the user agent it asks for.
#[derive(Clone)]
struct Stream {
    url: Url,
    user_agent: Option<String>,
}

struct Provider {
    origin: Origin,
    http: OutsideClient,
    capabilities: LiveCapabilities,
    /// The feeds' streams, from the playlist read last.
    streams: tokio::sync::RwLock<HashMap<FeedId, Stream>>,
    in_use: InUse,
}

impl Provider {
    fn new(origin: Origin, http: OutsideClient) -> Self {
        Self {
            origin,
            http,
            capabilities: LiveCapabilities::default(),
            streams: tokio::sync::RwLock::new(HashMap::new()),
            in_use: InUse::default(),
        }
    }

    /// Reads the playlist, and keeps its streams' addresses.
    async fn read(&self) -> Result<Playlist, LiveError> {
        let bytes = match &self.origin {
            Origin::Address(url) => {
                let call = Call::get(url.clone()).timeout(PLAYLIST_WAIT).at_most(PLAYLIST_AT_MOST);
                let answer = self.http.send(call).await.map_err(unavailable)?;
                match answer.status.as_u16() {
                    200..=299 => answer.body,
                    401 | 403 => return Err(LiveError::Refused),
                    404 | 410 => return Err(LiveError::NotFound),
                    status => return Err(LiveError::Unavailable(format!("the playlist's server answered {status}"))),
                }
            }
            Origin::File(path) => {
                let meta = tokio::fs::metadata(path).await.map_err(|_| LiveError::NotFound)?;
                if !meta.is_file() {
                    return Err(LiveError::NotFound);
                }
                if meta.len() > PLAYLIST_AT_MOST as u64 {
                    return Err(LiveError::TooLarge);
                }
                tokio::fs::read(path).await.map_err(|_| LiveError::NotFound)?
            }
        };
        let text = String::from_utf8_lossy(&bytes);
        if !text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") {
            return Err(LiveError::Malformed("not an M3U playlist".into()));
        }
        let playlist = parse(&text);
        let streams = playlist
            .entries
            .iter()
            .map(|e| (e.id.clone(), Stream { url: e.url.clone(), user_agent: e.user_agent.clone() }))
            .collect();
        *self.streams.write().await = streams;
        Ok(playlist)
    }

    async fn stream_of(&self, feed: &FeedId) -> Option<Stream> {
        self.streams.read().await.get(feed).cloned()
    }
}

impl LiveProvider for Provider {
    fn capabilities(&self) -> &LiveCapabilities {
        &self.capabilities
    }

    fn lineup(&self) -> BoxFuture<'_, Result<live_api::Lineup, LiveError>> {
        Box::pin(async move {
            let playlist = self.read().await?;
            let feeds = playlist
                .entries
                .into_iter()
                .map(|e| Feed {
                    divider: is_divider(&e.name),
                    quality: quality_in(&e.name),
                    id: e.id,
                    name: e.name,
                    number: e.number,
                    group: e.group,
                    logo: e.logo,
                    guide_id: e.guide_id,
                })
                .collect();
            Ok(live_api::Lineup { feeds, guide: playlist.guide })
        })
    }

    /// The playlist says nothing of connections: only this server's.
    fn connections(&self) -> BoxFuture<'_, Result<ConnectionStatus, LiveError>> {
        let status = ConnectionStatus { limit: None, in_use: Some(self.in_use.count()), subscription: None };
        Box::pin(std::future::ready(Ok(status)))
    }

    fn tune<'a>(&'a self, feed: &'a FeedId, _quality: Option<Quality>) -> BoxFuture<'a, Result<Tuned, LiveError>> {
        Box::pin(async move {
            let stream = match self.stream_of(feed).await {
                Some(stream) => stream,
                // A server started since the playlist was read.
                None => {
                    self.read().await?;
                    self.stream_of(feed).await.ok_or(LiveError::NotFound)?
                }
            };
            let mut call = Call::get(stream.url);
            if let Some(agent) = stream.user_agent.and_then(|a| HeaderValue::from_str(&a).ok()) {
                call.headers.insert(USER_AGENT, agent);
            }
            tune_address(&self.http, call, &self.in_use).await
        })
    }

    fn logo<'a>(&'a self, logo: &'a Url) -> BoxFuture<'a, Result<Bytes, LiveError>> {
        Box::pin(fetch_logo(&self.http, logo))
    }
}
