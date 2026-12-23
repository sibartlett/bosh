//! The `hdhomerun` integration ([live.md](../../../specs/live.md#providers)):
//! a SiliconDust HDHomeRun tuner (or anything that answers as one, such as
//! Threadfin), found on the local network ([`discovery`]) or by its address.
//! Its network API is small: `discover.json` says what it is and how many
//! tuners it has, `lineup.json` lists its channels and their streams, and
//! `status.json` its tuners in use. A tuner with every tuner busy answers a
//! stream with `503`.
//!
//! Its guide, where it has one, is SiliconDust's for the device (a few
//! hours ahead), fetched with the device's own key (`DeviceAuth`), which is
//! never stored or logged.
//!
//! The tuner's address is kept as a secret, as every provider's is; its id
//! as a setting, so it's known when its address changes.

pub mod discovery;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use integrations::{
    BoxFuture, Call, Config, Connection, ConnectionContext, Fact, Health, Integration, Limits, OpenError, Opened,
    OutsideClient, Reason, Role, RoleHandle, Secrets, Summary,
};
use live_api::http::{InUse, fetch_logo, tune_address, unavailable};
use live_api::{
    ConnectionStatus, DateTime, FEEDS_AT_MOST, Feed, FeedId, GuideChannel, GuideChannelId, GuideError, GuideSource,
    LIST_AT_MOST, LONG_TEXT_AT_MOST, LiveCapabilities, LiveError, LiveProvider, NAME_AT_MOST, Place, Program, Quality,
    TITLE_AT_MOST, Tuned, bounded, guide_error, is_divider, quality_in, web_address,
};
use schemars::Schema;
use serde::Deserialize;
use serde_json::Value;
use url::Url;

pub use discovery::Discovery;

pub const ADDRESS: &str = "address";
pub const DEVICE_ID: &str = "device_id";
/// SiliconDust's guide for a device.
pub const GUIDE_API: &str = "https://api.hdhomerun.com/api/guide.php";
/// The largest answer read from the tuner.
const ANSWER_AT_MOST: usize = 8 * 1024 * 1024;
const CALL_WAIT: Duration = Duration::from_secs(20);

/// The `hdhomerun` integration.
#[derive(Debug, Clone)]
pub struct Hdhomerun {
    guide_api: Url,
}

impl Default for Hdhomerun {
    fn default() -> Self {
        Self { guide_api: Url::parse(GUIDE_API).unwrap_or_else(|_| unreachable_url()) }
    }
}

/// An address that can't be: the guide's, if SiliconDust's couldn't be
/// read (it always can).
fn unreachable_url() -> Url {
    Url::from_directory_path("/").unwrap_or_else(|()| Url::parse("http://0.0.0.0/").unwrap_or_else(|_| unreachable!()))
}

impl Hdhomerun {
    /// The guide at another address than SiliconDust's: for tests.
    pub fn with_guide_api(guide_api: Url) -> Self {
        Self { guide_api }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[allow(dead_code, reason = "kept for the device's identity, read by `live`")]
    device_id: Option<String>,
}

fn address(secrets: &Secrets) -> Option<Url> {
    let text = secrets.get(ADDRESS)?.expose().trim().to_owned();
    // An address typed without its scheme: "192.168.1.20".
    let text = if text.contains("://") { text } else { format!("http://{text}") };
    let mut url = web_address(&text)?;
    url.set_query(None);
    url.set_fragment(None);
    url.set_path("/");
    Some(url)
}

impl Integration for Hdhomerun {
    fn id(&self) -> &'static str {
        "hdhomerun"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::LiveProvider, Role::GuideSource]
    }

    fn config_schema(&self) -> Schema {
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                ADDRESS: {
                    "type": "string",
                    "title": "connections.integrations.hdhomerun.address",
                    "description": "connections.integrations.hdhomerun.addressHelp",
                    "writeOnly": true,
                },
                DEVICE_ID: {
                    "type": "string",
                    "title": "connections.integrations.hdhomerun.deviceId",
                    "description": "connections.integrations.hdhomerun.deviceIdHelp",
                },
            },
            "required": [ADDRESS],
        });
        match schema {
            Value::Object(map) => Schema::from(map),
            _ => Schema::default(),
        }
    }

    fn limits(&self) -> Limits {
        Limits { per_window: 20, window: Duration::from_secs(1), at_once: 4 }
    }

    fn address(&self, _config: &Config, secrets: &Secrets) -> Option<Url> {
        address(secrets)
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            config.parse::<Settings>().map_err(|_| OpenError::new(Reason::new("settings_invalid")))?;
            let base = address(&secrets).ok_or_else(|| OpenError::new(Reason::new("live.address_not_web")))?;
            let provider = Arc::new(Provider {
                base,
                http: cx.http,
                guide_api: self.guide_api.clone(),
                capabilities: LiveCapabilities { limit_known: true, tuner: true, ..Default::default() },
                in_use: InUse::default(),
                streams: tokio::sync::RwLock::new(HashMap::new()),
                device: tokio::sync::RwLock::new(None),
                guide: tokio::sync::RwLock::new(None),
            });
            let device = provider.discover().await.map_err(|err| {
                cx.log.info(&format!("the tuner didn't answer: {err}"));
                OpenError::new(Reason::new(match err {
                    LiveError::Malformed(_) => "hdhomerun.not_a_tuner",
                    _ => "cant_connect",
                }))
            })?;
            let lineup = provider.lineup().await.map_err(|_| OpenError::new(Reason::new("cant_connect")))?;
            let mut facts = vec![
                Fact::new("live.lineup").with("channels", lineup.feeds.len().to_string()).with("groups", "0"),
                Fact::new("live.connections").with("limit", device.tuners.to_string()),
            ];
            if let Some(name) = &device.name {
                facts.push(Fact::new("hdhomerun.device").with("name", name.clone()).with("id", device.id.clone()));
            }
            Ok(Opened {
                connection: Arc::new(TunerConnection { provider, roles: cx.roles }),
                summary: Summary { facts },
            })
        })
    }
}

struct TunerConnection {
    provider: Arc<Provider>,
    roles: Vec<Role>,
}

impl Connection for TunerConnection {
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move {
            match self.provider.discover().await {
                Ok(_) => Health::Online,
                Err(_) => Health::offline(Reason::new("cant_connect")),
            }
        })
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        if !self.roles.contains(&role) {
            return None;
        }
        match role {
            Role::LiveProvider => Some(live_api::provider_handle(self.provider.clone())),
            Role::GuideSource => Some(live_api::guide_source_handle(self.provider.clone())),
            _ => None,
        }
    }
}

/// An address as the tuner gives them: plain HTTP.
pub(crate) fn http_address(text: &str) -> Option<Url> {
    Url::parse(text).ok().filter(|url| url.scheme() == "http")
}

/// What `discover.json` says.
#[derive(Debug, Clone)]
struct Device {
    id: String,
    name: Option<String>,
    tuners: u32,
    /// The address it names itself by (`BaseURL`), whose host its lineup's
    /// streams are on: its IP address, whatever name it was reached by.
    own_address: Option<Url>,
    /// The device's key for SiliconDust's guide: never stored or logged.
    auth: Option<String>,
}

struct Provider {
    base: Url,
    http: OutsideClient,
    guide_api: Url,
    capabilities: LiveCapabilities,
    in_use: InUse,
    /// Each channel's stream, from the lineup read last.
    streams: tokio::sync::RwLock<HashMap<FeedId, Url>>,
    device: tokio::sync::RwLock<Option<Device>>,
    /// SiliconDust's guide, as fetched for the last channels asked for.
    guide: tokio::sync::RwLock<Option<Vec<Value>>>,
}

impl Provider {
    async fn get(&self, url: Url) -> Result<Value, LiveError> {
        let answer =
            self.http.send(Call::get(url).timeout(CALL_WAIT).at_most(ANSWER_AT_MOST)).await.map_err(unavailable)?;
        if !answer.status.is_success() {
            return Err(LiveError::Unavailable(format!("the tuner answered {}", answer.status.as_u16())));
        }
        serde_json::from_slice(&answer.body).map_err(|_| LiveError::Malformed("not JSON".into()))
    }

    fn at(&self, path: &str) -> Result<Url, LiveError> {
        self.base.join(path).map_err(|_| LiveError::Malformed("the address".into()))
    }

    /// What the tuner is, read again.
    async fn discover(&self) -> Result<Device, LiveError> {
        let answer = self.get(self.at("discover.json")?).await?;
        let text = |key: &str| answer[key].as_str().and_then(|s| bounded(s, NAME_AT_MOST));
        let id = text("DeviceID").ok_or_else(|| LiveError::Malformed("not a tuner".into()))?;
        let tuners = answer["TunerCount"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(1).clamp(1, 64);
        let device = Device {
            id,
            name: text("FriendlyName").or_else(|| text("ModelNumber")),
            tuners,
            own_address: answer["BaseURL"].as_str().and_then(http_address),
            auth: answer["DeviceAuth"].as_str().filter(|a| !a.is_empty() && a.len() <= 512).map(str::to_owned),
        };
        *self.device.write().await = Some(device.clone());
        Ok(device)
    }

    async fn device(&self) -> Result<Device, LiveError> {
        let known = self.device.read().await.clone();
        match known {
            Some(device) => Ok(device),
            None => self.discover().await,
        }
    }

    /// A stream's address, when it's on the tuner itself: on the host typed,
    /// or on that of `own`, the address the tuner names itself by, and then
    /// read at the address typed all the same. A lineup that points
    /// elsewhere isn't followed.
    fn stream_address(&self, text: &str, own: Option<&Url>) -> Option<Url> {
        let mut url = http_address(text)?;
        let own = own.filter(|own| own.host() == url.host());
        // Beside its pages, which may be reached at another port, or over
        // HTTPS. A tuner's streams have a port of their own (5004).
        if own.is_some_and(|own| own.port_or_known_default() == url.port_or_known_default()) {
            let mut at = self.base.clone();
            at.set_path(url.path());
            at.set_query(url.query());
            return Some(at);
        }
        if own.is_some() {
            url.set_host(self.base.host_str()).ok()?;
        }
        (url.host() == self.base.host()).then_some(url)
    }

    /// The tuners in use, as `status.json` says.
    async fn tuners_in_use(&self) -> Result<u32, LiveError> {
        let status = self.get(self.at("status.json")?).await?;
        let busy = status
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["Resource"].as_str().is_some_and(|r| r.starts_with("tuner")))
            .filter(|t| ["VctNumber", "Frequency", "TargetIP"].iter().any(|k| !t[*k].is_null()))
            .count();
        Ok(u32::try_from(busy).unwrap_or(u32::MAX))
    }

    /// SiliconDust's guide for the device: its channels, each with its
    /// programs.
    async fn guide(&self) -> Result<Vec<Value>, LiveError> {
        let Some(auth) = self.device().await?.auth else {
            return Ok(Vec::new());
        };
        let mut url = self.guide_api.clone();
        url.query_pairs_mut().append_pair("DeviceAuth", &auth);
        let answer = self.get(url).await?;
        let channels: Vec<Value> =
            answer.as_array().cloned().unwrap_or_default().into_iter().take(FEEDS_AT_MOST).collect();
        *self.guide.write().await = Some(channels.clone());
        Ok(channels)
    }
}

impl LiveProvider for Provider {
    fn capabilities(&self) -> &LiveCapabilities {
        &self.capabilities
    }

    fn lineup(&self) -> BoxFuture<'_, Result<live_api::Lineup, LiveError>> {
        Box::pin(async move {
            // What it is, asked again too, as its address may have changed:
            // else as it last said.
            let (found, answer) = tokio::join!(self.discover(), self.get(self.at("lineup.json")?));
            let answer = answer?;
            let device = match found {
                Ok(device) => Some(device),
                Err(_) => self.device.read().await.clone(),
            };
            let own = device.and_then(|device| device.own_address);
            let mut streams = HashMap::new();
            let mut feeds = Vec::new();
            for channel in answer.as_array().into_iter().flatten().take(FEEDS_AT_MOST) {
                // A channel it can't decode is no channel to watch.
                if channel["DRM"].as_u64() == Some(1) {
                    continue;
                }
                let Some(number) = channel["GuideNumber"].as_str().and_then(|n| bounded(n, NAME_AT_MOST)) else {
                    continue;
                };
                let Some(url) = channel["URL"].as_str().and_then(|u| self.stream_address(u, own.as_ref())) else {
                    continue;
                };
                let name = channel["GuideName"]
                    .as_str()
                    .and_then(|n| bounded(n, NAME_AT_MOST))
                    .unwrap_or_else(|| number.clone());
                let quality = if channel["HD"].as_u64() == Some(1) { Some(Quality::Hd) } else { quality_in(&name) };
                let id = FeedId(number.clone());
                streams.insert(id.clone(), url);
                feeds.push(Feed {
                    id,
                    divider: is_divider(&name),
                    name,
                    guide_id: Some(number.clone()),
                    number: Some(number),
                    group: None,
                    logo: None,
                    quality,
                });
            }
            *self.streams.write().await = streams;
            Ok(live_api::Lineup { feeds, guide: None })
        })
    }

    fn connections(&self) -> BoxFuture<'_, Result<ConnectionStatus, LiveError>> {
        Box::pin(async move {
            let device = self.device().await?;
            let busy = self.tuners_in_use().await.unwrap_or(0);
            Ok(ConnectionStatus {
                limit: Some(device.tuners),
                in_use: Some(busy.max(self.in_use.count())),
                subscription: None,
            })
        })
    }

    fn tune<'a>(
        &'a self,
        feed: &'a FeedId,
        _quality: Option<Quality>,
        place: &'a Place,
    ) -> BoxFuture<'a, Result<Tuned, LiveError>> {
        Box::pin(async move {
            let known = self.streams.read().await.get(feed).cloned();
            let url = match known {
                Some(url) => url,
                None => {
                    self.lineup().await?;
                    self.streams.read().await.get(feed).cloned().ok_or(LiveError::NotFound)?
                }
            };
            tune_address(&self.http, Call::get(url), &self.in_use, place).await
        })
    }

    fn logo<'a>(&'a self, logo: &'a Url) -> BoxFuture<'a, Result<Bytes, LiveError>> {
        Box::pin(fetch_logo(&self.http, logo))
    }
}

impl GuideSource for Provider {
    fn guide_channels(&self) -> BoxFuture<'_, Result<Vec<GuideChannel>, GuideError>> {
        Box::pin(async move {
            let channels = self.guide().await.map_err(guide_error)?;
            Ok(channels
                .iter()
                .filter_map(|c| {
                    let number = c["GuideNumber"].as_str().and_then(|n| bounded(n, NAME_AT_MOST))?;
                    // A tuner's channel is named by its call sign ("WLS-DT").
                    let name = c["GuideName"].as_str().and_then(|n| bounded(n, NAME_AT_MOST));
                    Some(GuideChannel {
                        id: GuideChannelId(number.clone()),
                        name: name.clone().unwrap_or_else(|| number.clone()),
                        other_names: Vec::new(),
                        call_sign: name,
                        numbers: vec![number],
                        affiliate: c["Affiliate"].as_str().and_then(|a| bounded(a, NAME_AT_MOST)),
                        logo: c["ImageURL"].as_str().and_then(live_api::listed_address),
                    })
                })
                .collect())
        })
    }

    fn programs<'a>(
        &'a self,
        channels: &'a [GuideChannelId],
        window: std::ops::Range<DateTime>,
    ) -> BoxStream<'a, Result<Program, GuideError>> {
        let wanted: std::collections::HashSet<String> = channels.iter().map(|c| c.0.clone()).collect();
        let read = async move {
            let known = self.guide.read().await.clone();
            let guide = match known {
                Some(guide) => guide,
                None => match self.guide().await {
                    Ok(guide) => guide,
                    Err(err) => return vec![Err(guide_error(err))],
                },
            };
            let mut programs = Vec::new();
            for channel in &guide {
                let Some(number) = channel["GuideNumber"].as_str().filter(|n| wanted.contains(*n)) else { continue };
                for item in channel["Guide"].as_array().into_iter().flatten().take(500) {
                    if let Some(program) = program(number, item)
                        && program.end > window.start
                        && program.start < window.end
                    {
                        programs.push(Ok(program));
                    }
                }
            }
            programs
        };
        futures_util::stream::once(read).flat_map(futures_util::stream::iter).boxed()
    }
}

/// One of SiliconDust's guide's programs.
fn program(channel: &str, item: &Value) -> Option<Program> {
    let moment = |key: &str| item[key].as_i64().and_then(|s| jiff::Timestamp::from_second(s).ok());
    let (start, end) = (moment("StartTime")?, moment("EndTime")?);
    if end <= start {
        return None;
    }
    let text = |key: &str, at_most| item[key].as_str().and_then(|s| bounded(s, at_most));
    let (season, episode) = item["EpisodeNumber"].as_str().map(season_episode).unwrap_or((None, None));
    let air_date = item["OriginalAirdate"]
        .as_i64()
        .filter(|s| *s > 0)
        .and_then(|s| jiff::Timestamp::from_second(s).ok())
        .map(|t| jiff::tz::TimeZone::UTC.to_datetime(t).date());
    Some(Program {
        channel: GuideChannelId(channel.to_owned()),
        start,
        end,
        title: text("Title", TITLE_AT_MOST)?,
        episode_title: text("EpisodeTitle", TITLE_AT_MOST),
        description: text("Synopsis", LONG_TEXT_AT_MOST),
        kind: None,
        program_id: None,
        series_id: text("SeriesID", NAME_AT_MOST),
        season,
        episode,
        original_air_date: air_date,
        year: None,
        new: false,
        live: false,
        genres: item["Filter"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().and_then(|f| bounded(f, NAME_AT_MOST)))
            .take(LIST_AT_MOST)
            .collect(),
        ratings: Vec::new(),
    })
}

/// `S01E02`.
fn season_episode(text: &str) -> (Option<u32>, Option<u32>) {
    let upper = text.to_ascii_uppercase();
    let Some(rest) = upper.strip_prefix('S') else { return (None, None) };
    let Some((season, episode)) = rest.split_once('E') else { return (None, None) };
    (season.parse().ok(), episode.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guides_programs_are_read() {
        let item = serde_json::json!({
            "StartTime": 1_795_737_600, "EndTime": 1_795_741_200, "Title": "News", "EpisodeNumber": "S02E14",
            "OriginalAirdate": 1_795_737_600, "Filter": ["News"], "ImageURL": "file:///etc/passwd"
        });
        let p = program("5.1", &item).unwrap();
        assert_eq!((p.start.as_second(), p.end.as_second() - p.start.as_second()), (1_795_737_600, 3_600));
        assert_eq!((p.season, p.episode), (Some(2), Some(14)));
        assert_eq!(p.original_air_date.map(|d| d.to_string()).as_deref(), Some("2026-11-27"));
        assert_eq!(p.genres, ["News"]);
    }

    #[test]
    fn an_address_is_taken_without_its_scheme() {
        let secrets = |a: &str| {
            Secrets::new([(ADDRESS.to_owned(), integrations::Secret::new(a.to_owned()))].into_iter().collect())
        };
        assert_eq!(address(&secrets("192.168.1.20")).unwrap().as_str(), "http://192.168.1.20/");
        assert_eq!(address(&secrets("http://192.168.1.20:80/x?y")).unwrap().as_str(), "http://192.168.1.20/");
        assert!(address(&secrets("file:///etc/passwd")).is_none());
    }
}
