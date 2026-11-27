//! The `xtream` integration ([live.md](../../../specs/live.md#providers)):
//! Xtream Codes accounts, the API most IPTV providers speak, as Pley reads
//! them. `player_api.php` says what the account is (its state, expiry and
//! connections) and lists its channels and their categories; channel `n`
//! plays at `/live/{user}/{password}/{n}.ts`; the guide is `xmltv.php`,
//! read as an XMLTV guide ([`live_xmltv::GuideFile`]). Servers send numbers
//! as strings or numbers as they like, so everything is read loosely.
//!
//! The server's address, the user name and the password are all secrets:
//! each is in the addresses the account's streams and guide are at.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream::BoxStream;
use integrations::{
    BoxFuture, Call, Config, Connection, ConnectionContext, Fact, Health, Integration, Limits, OpenError, Opened,
    OutsideClient, Reason, Role, RoleHandle, Secrets, Summary,
};
use live_api::http::{InUse, fetch_logo, tune_address, unavailable};
use live_api::{
    ConnectionStatus, DateTime, FEEDS_AT_MOST, Feed, FeedId, GuideChannel, GuideChannelId, GuideError, GuideSource,
    LiveCapabilities, LiveError, LiveProvider, NAME_AT_MOST, PLAYLIST_AT_MOST, Program, Quality, Subscription,
    SubscriptionState, Tuned, bounded, is_divider, quality_in,
};
use live_xmltv::{GuideFile, Origin};
use schemars::Schema;
use serde_json::Value;
use url::Url;

pub const SERVER: &str = "server";
pub const USERNAME: &str = "username";
pub const PASSWORD: &str = "password";
/// The largest account answer read.
const ACCOUNT_AT_MOST: usize = 1024 * 1024;
const CALL_WAIT: Duration = Duration::from_secs(60);

/// The `xtream` integration.
#[derive(Debug, Clone, Default)]
pub struct Xtream;

/// An account's server and sign-in.
#[derive(Clone)]
struct Account {
    /// `http://host:port`, without `player_api.php`.
    base: Url,
    username: String,
    password: String,
}

/// The server's address as given: a trailing slash, or `player_api.php`
/// pasted along, are dropped.
pub fn base(text: &str) -> Option<Url> {
    let mut url = Url::parse(text.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    // The query first, so an address pasted whole loses its page too.
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/');
    let path = path.strip_suffix("/player_api.php").or_else(|| path.strip_suffix("/get.php")).unwrap_or(path);
    let path = format!("{}/", path.trim_end_matches('/'));
    url.set_path(&path);
    Some(url)
}

impl Account {
    fn of(secrets: &Secrets) -> Result<Self, &'static str> {
        let get = |name| secrets.get(name).map(|s| s.expose().trim().to_owned()).filter(|s| !s.is_empty());
        let (Some(server), Some(username), Some(password)) = (get(SERVER), get(USERNAME), get(PASSWORD)) else {
            return Err("settings_invalid");
        };
        let base = base(&server).ok_or("live.address_not_web")?;
        Ok(Self { base, username, password })
    }

    fn api(&self, action: Option<&str>) -> Option<Url> {
        let mut url = self.base.join("player_api.php").ok()?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("username", &self.username);
            pairs.append_pair("password", &self.password);
            if let Some(action) = action {
                pairs.append_pair("action", action);
            }
        }
        Some(url)
    }

    fn stream(&self, id: &str) -> Option<Url> {
        let mut url = self.base.clone();
        url.path_segments_mut().ok()?.pop_if_empty().extend([
            "live",
            &self.username,
            &self.password,
            &format!("{id}.ts"),
        ]);
        Some(url)
    }

    fn guide(&self) -> Option<Url> {
        let mut url = self.base.join("xmltv.php").ok()?;
        url.query_pairs_mut().append_pair("username", &self.username).append_pair("password", &self.password);
        Some(url)
    }
}

impl Integration for Xtream {
    fn id(&self) -> &'static str {
        "xtream"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::LiveProvider, Role::GuideSource]
    }

    fn config_schema(&self) -> Schema {
        let secret = |title: &str, help: &str| {
            serde_json::json!({
                "type": "string",
                "title": title,
                "description": help,
                "writeOnly": true,
            })
        };
        let schema = serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                SERVER: secret("connections.integrations.xtream.server", "connections.integrations.xtream.serverHelp"),
                USERNAME: secret("connections.integrations.xtream.username", "connections.integrations.xtream.usernameHelp"),
                PASSWORD: secret("connections.integrations.xtream.password", "connections.integrations.xtream.passwordHelp"),
            },
            "required": [SERVER, USERNAME, PASSWORD],
        });
        match schema {
            Value::Object(map) => Schema::from(map),
            _ => Schema::default(),
        }
    }

    fn limits(&self) -> Limits {
        Limits { per_window: 20, window: Duration::from_secs(1), at_once: 6 }
    }

    fn address(&self, _config: &Config, secrets: &Secrets) -> Option<Url> {
        Account::of(secrets).ok().map(|a| a.base)
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        _config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let account = Account::of(&secrets).map_err(|key| OpenError::new(Reason::new(key)))?;
            let guide_url = account.guide().ok_or_else(|| OpenError::new(Reason::new("live.address_not_web")))?;
            let guide = Arc::new(GuideFile::new(Origin::Address(guide_url), cx.http.clone(), cx.cache_dir));
            let provider = Arc::new(Provider {
                account,
                http: cx.http,
                capabilities: LiveCapabilities { limit_known: true, subscription_status: true, ..Default::default() },
                in_use: InUse::default(),
                guide,
            });
            let fail = |err: LiveError| {
                cx.log.info(&format!("the account didn't open: {err}"));
                OpenError::new(Reason::new(match err {
                    LiveError::Refused => "live.refused",
                    LiveError::Malformed(_) => "xtream.not_xtream",
                    _ => "cant_connect",
                }))
            };
            let info = provider.account().await.map_err(fail)?;
            let (feeds, _) = provider.feeds().await.map_err(fail)?;
            let mut facts =
                vec![live_m3u_like_fact(feeds.iter().map(|f| f.group.as_deref())), subscription_fact(&info)];
            if let Some(limit) = info.max_connections {
                facts.push(Fact::new("live.connections").with("limit", limit.to_string()));
            }
            let summary = Summary { facts };
            Ok(Opened { connection: Arc::new(XtreamConnection { provider, roles: cx.roles }), summary })
        })
    }
}

/// `live.lineup`, with its `channels` and `groups` counted.
fn live_m3u_like_fact<'a>(groups: impl Iterator<Item = Option<&'a str>>) -> Fact {
    let mut channels = 0usize;
    let mut names = std::collections::HashSet::new();
    for group in groups {
        channels += 1;
        names.extend(group);
    }
    Fact::new("live.lineup").with("channels", channels.to_string()).with("groups", names.len().to_string())
}

fn subscription_fact(info: &AccountInfo) -> Fact {
    let state = match info.subscription.state {
        SubscriptionState::Active => "active",
        SubscriptionState::Trial => "trial",
        SubscriptionState::Expired => "expired",
        SubscriptionState::Disabled => "disabled",
    };
    let mut fact = Fact::new("live.subscription").with("state", state);
    if let Some(expires) = info.subscription.expires {
        fact = fact.with("expires", expires.to_string());
    }
    fact
}

struct XtreamConnection {
    provider: Arc<Provider>,
    roles: Vec<Role>,
}

impl Connection for XtreamConnection {
    /// Offline when the account is refused or has expired.
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move {
            match self.provider.account().await {
                Ok(info) => match info.subscription.state {
                    SubscriptionState::Expired => Health::offline(Reason::new("live.expired")),
                    SubscriptionState::Disabled => Health::offline(Reason::new("live.refused")),
                    _ => Health::Online,
                },
                Err(LiveError::Refused) => Health::offline(Reason::new("live.refused")),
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

/// What the server says of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AccountInfo {
    subscription: Subscription,
    max_connections: Option<u32>,
    active_connections: Option<u32>,
}

struct Provider {
    account: Account,
    http: OutsideClient,
    capabilities: LiveCapabilities,
    in_use: InUse,
    guide: Arc<GuideFile>,
}

impl Provider {
    async fn get(&self, url: Url, at_most: usize) -> Result<Value, LiveError> {
        let answer = self.http.send(Call::get(url).timeout(CALL_WAIT).at_most(at_most)).await.map_err(unavailable)?;
        match answer.status.as_u16() {
            200..=299 => {}
            401 | 403 => return Err(LiveError::Refused),
            status => return Err(LiveError::Unavailable(format!("the server answered {status}"))),
        }
        serde_json::from_slice(&answer.body).map_err(|_| LiveError::Malformed("not JSON".into()))
    }

    async fn account(&self) -> Result<AccountInfo, LiveError> {
        let url = self.account.api(None).ok_or(LiveError::Malformed("the address".into()))?;
        account_info(&self.get(url, ACCOUNT_AT_MOST).await?)
    }

    /// The account's channels, their categories named.
    async fn feeds(&self) -> Result<(Vec<Feed>, ()), LiveError> {
        let url = self.account.api(Some("get_live_categories")).ok_or(LiveError::Malformed("the address".into()))?;
        let categories = categories(&self.get(url, PLAYLIST_AT_MOST).await?);
        let url = self.account.api(Some("get_live_streams")).ok_or(LiveError::Malformed("the address".into()))?;
        let streams = self.get(url, PLAYLIST_AT_MOST).await?;
        // A lapsed account's panel answers with its account, not a list:
        // never read as a lineup of nothing.
        if !streams.is_array() {
            return Err(if streams.get("user_info").is_some() {
                LiveError::Refused
            } else {
                LiveError::Malformed("not a list of channels".into())
            });
        }
        Ok((feeds(&streams, &categories), ()))
    }
}

impl LiveProvider for Provider {
    fn capabilities(&self) -> &LiveCapabilities {
        &self.capabilities
    }

    fn lineup(&self) -> BoxFuture<'_, Result<live_api::Lineup, LiveError>> {
        Box::pin(async move {
            let (feeds, ()) = self.feeds().await?;
            Ok(live_api::Lineup { feeds, guide: None })
        })
    }

    fn connections(&self) -> BoxFuture<'_, Result<ConnectionStatus, LiveError>> {
        Box::pin(async move {
            let info = self.account().await?;
            let own = self.in_use.count();
            Ok(ConnectionStatus {
                limit: info.max_connections,
                in_use: Some(info.active_connections.unwrap_or(0).max(own)),
                subscription: Some(info.subscription),
            })
        })
    }

    fn tune<'a>(&'a self, feed: &'a FeedId, _quality: Option<Quality>) -> BoxFuture<'a, Result<Tuned, LiveError>> {
        Box::pin(async move {
            // A stream's id is its number; anything else is no feed of its.
            if feed.0.is_empty() || !feed.0.bytes().all(|b| b.is_ascii_digit()) || feed.0.len() > 18 {
                return Err(LiveError::NotFound);
            }
            let url = self.account.stream(&feed.0).ok_or(LiveError::NotFound)?;
            match tune_address(&self.http, Call::get(url), &self.in_use).await {
                // The panel says 404 for a stream it doesn't have.
                Err(LiveError::Unavailable(why)) if why.ends_with(" 404") => Err(LiveError::NotFound),
                tuned => tuned,
            }
        })
    }

    fn logo<'a>(&'a self, logo: &'a Url) -> BoxFuture<'a, Result<Bytes, LiveError>> {
        Box::pin(fetch_logo(&self.http, logo))
    }
}

impl GuideSource for Provider {
    fn guide_channels(&self) -> BoxFuture<'_, Result<Vec<GuideChannel>, GuideError>> {
        self.guide.guide_channels()
    }

    fn programs<'a>(
        &'a self,
        channels: &'a [GuideChannelId],
        window: std::ops::Range<DateTime>,
    ) -> BoxStream<'a, Result<Program, GuideError>> {
        self.guide.programs(channels, window)
    }
}

/// The account in `player_api.php`'s answer.
fn account_info(answer: &Value) -> Result<AccountInfo, LiveError> {
    let info = &answer["user_info"];
    if !info.is_object() {
        return Err(LiveError::Malformed("not an Xtream Codes server".into()));
    }
    if number(&info["auth"]) == Some(0) {
        return Err(LiveError::Refused);
    }
    let status = text(&info["status"]).unwrap_or_else(|| "Active".into());
    let trial = number(&info["is_trial"]) == Some(1);
    let state = match status.to_ascii_lowercase().as_str() {
        "expired" => SubscriptionState::Expired,
        "banned" | "disabled" => SubscriptionState::Disabled,
        _ if trial => SubscriptionState::Trial,
        _ => SubscriptionState::Active,
    };
    let count = |v: &Value| number(v).and_then(|n| u32::try_from(n).ok());
    Ok(AccountInfo {
        subscription: Subscription {
            state,
            expires: number(&info["exp_date"]).filter(|t| *t > 0).map(|secs| secs.saturating_mul(1000)),
        },
        max_connections: count(&info["max_connections"]).filter(|n| *n > 0),
        active_connections: count(&info["active_cons"]),
    })
}

/// The categories' names by id, from `get_live_categories`.
fn categories(answer: &Value) -> Vec<(String, String)> {
    answer
        .as_array()
        .into_iter()
        .flatten()
        .take(10_000)
        .filter_map(|c| {
            Some((text(&c["category_id"])?, text(&c["category_name"]).and_then(|n| bounded(&n, NAME_AT_MOST))?))
        })
        .collect()
}

/// The channels, from `get_live_streams`, their categories named.
fn feeds(answer: &Value, categories: &[(String, String)]) -> Vec<Feed> {
    let names: std::collections::HashMap<&str, &str> =
        categories.iter().map(|(id, name)| (id.as_str(), name.as_str())).collect();
    answer
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| text(&s["stream_type"]).is_none_or(|t| t == "live" || t == "created_live" || t == "radio_streams"))
        .filter_map(|s| {
            let id = number(&s["stream_id"]).filter(|id| *id >= 0)?;
            let name =
                text(&s["name"]).and_then(|n| bounded(&n, NAME_AT_MOST)).unwrap_or_else(|| format!("Channel {id}"));
            let group = text(&s["category_id"]).and_then(|c| names.get(c.as_str()).map(|n| (*n).to_owned()));
            Some(Feed {
                id: FeedId(id.to_string()),
                number: number(&s["num"]).filter(|n| *n > 0).map(|n| n.to_string()),
                logo: text(&s["stream_icon"]).and_then(|l| live_xmltv::web_address(&l)),
                guide_id: text(&s["epg_channel_id"]).and_then(|g| bounded(&g, NAME_AT_MOST)),
                quality: quality_in(&name),
                divider: is_divider(&name),
                name,
                group,
            })
        })
        .take(FEEDS_AT_MOST)
        .collect()
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn number(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_accounts_and_channels_however_numbers_come() {
        let answer = json!({"user_info": {"auth": 1, "status": "Active", "exp_date": "1893456000",
            "max_connections": "2", "active_cons": 0, "is_trial": "0"}, "server_info": {}});
        let info = account_info(&answer).unwrap();
        assert_eq!(info.subscription.state, SubscriptionState::Active);
        assert_eq!(info.subscription.expires, Some(1_893_456_000_000));
        assert_eq!((info.max_connections, info.active_connections), (Some(2), Some(0)));
        assert_eq!(account_info(&json!({"user_info": {"auth": 0}})), Err(LiveError::Refused));
        assert!(account_info(&json!([])).is_err());
        let expired = account_info(&json!({"user_info": {"auth": 1, "status": "Expired"}})).unwrap();
        assert_eq!(expired.subscription.state, SubscriptionState::Expired);

        let cats = categories(&json!([{"category_id": "7", "category_name": "UK| General"}, {"category_id": 8}]));
        let list = feeds(
            &json!([
                {"num": 1, "name": "BBC One HD", "stream_type": "live", "stream_id": "123",
                 "stream_icon": "https://l/1.png", "epg_channel_id": "bbc1.uk", "category_id": "7"},
                {"num": "2", "name": "A film", "stream_type": "movie", "stream_id": 9},
                {"name": "No id"},
                {"name": "Logo elsewhere", "stream_id": 5, "stream_icon": "file:///etc/passwd"}
            ]),
            &cats,
        );
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id.0, "123");
        assert_eq!(list[0].group.as_deref(), Some("UK| General"));
        assert_eq!(list[0].quality, Some(Quality::Hd));
        assert_eq!(list[0].logo.as_ref().map(Url::as_str), Some("https://l/1.png"));
        assert_eq!(list[1].logo, None, "never a file");
    }

    #[test]
    fn addresses_follow_the_api() {
        let account = Account {
            base: base("http://tv.example.com:8080/player_api.php").unwrap(),
            username: "me".into(),
            password: "p/ss&".into(),
        };
        assert_eq!(account.base.as_str(), "http://tv.example.com:8080/");
        assert_eq!(
            account.api(Some("get_live_streams")).unwrap().as_str(),
            "http://tv.example.com:8080/player_api.php?username=me&password=p%2Fss%26&action=get_live_streams"
        );
        assert_eq!(account.stream("5").unwrap().as_str(), "http://tv.example.com:8080/live/me/p%2Fss&/5.ts");
        assert!(base("file:///etc/passwd").is_none());
        assert_eq!(
            base("http://tv.example.com:8080/get.php?username=u&password=p&type=m3u_plus").unwrap().as_str(),
            "http://tv.example.com:8080/"
        );
        assert_eq!(
            base("http://tv.example.com/panel/player_api.php/").unwrap().as_str(),
            "http://tv.example.com/panel/"
        );
    }
}
