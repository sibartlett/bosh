//! The connection chooses the network boundary. A profile supplies only
//! credentials for that boundary, never headers or a redirect destination.
use integrations::{
    BoxFuture, Call, Config, Connection, ConnectionContext, Connections, Health, Integration, Method, OpenError,
    Opened, OutsideClient, Reason, Redactor, Role, RoleHandle, Secret, Secrets, Summary,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use url::Url;
use utoipa::ToSchema;
use uuid::Uuid;

pub struct Service(pub &'static str);
impl Service {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "ntfy" => Some(Self("ntfy")),
            "discord" => Some(Self("discord")),
            _ => None,
        }
    }
}
struct Live(Arc<Sender>);
struct Sender {
    http: OutsideClient,
    origin: Option<Url>,
    online: AtomicBool,
}

pub fn origin(s: &str) -> Option<Url> {
    let authority = s.strip_prefix("https://")?.strip_suffix('/').unwrap_or(&s[8..]);
    if authority.is_empty()
        || authority.contains(['@', '/', '?', '#', '\\'])
        || s.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Url::parse(s).ok()
}

impl Integration for Service {
    fn id(&self) -> &'static str {
        self.0
    }
    fn roles(&self) -> &'static [Role] {
        &[Role::Notifier]
    }
    fn config_schema(&self) -> schemars::Schema {
        schemars::json_schema!({
        "type":"object","additionalProperties":false,"required":["audience","revision"],
        "properties":{"origin":{"type":"string"},"audience":{"type":"string","enum":["off","admins","everyone"]},"revision":{"type":"string"}}
        })
    }
    fn address(&self, config: &Config, _: &Secrets) -> Option<Url> {
        if self.0 != "ntfy" {
            return None;
        }
        origin(config.as_map().get("origin")?.as_str()?)
    }
    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let origin = self.address(&config, &secrets);
            if self.0 == "ntfy" && origin.is_none() {
                return Err(OpenError::new(Reason::new("address_not_found")));
            }
            Ok(Opened {
                connection: Arc::new(Live(Arc::new(Sender { http: cx.http, origin, online: AtomicBool::new(true) }))),
                summary: Summary::default(),
            })
        })
    }
}
impl Connection for Live {
    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::Notifier).then(|| self.0.clone() as RoleHandle)
    }
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move { health(self.0.online.load(Ordering::Relaxed)) })
    }
}
fn health(ok: bool) -> Health {
    if ok { Health::Online } else { Health::offline(Reason::new("cant_connect")) }
}

#[derive(PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub destination: String,
    pub token: Option<String>,
}
fn segment(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}
fn decimal(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}
impl Target {
    pub fn valid(&self, service: &str) -> bool {
        let s = &self.destination;
        match service {
            "ntfy" => {
                s.len() <= 64
                    && segment(s)
                    && self
                        .token
                        .as_ref()
                        .is_none_or(|t| !t.is_empty() && t.len() <= 4096 && t.bytes().all(|c| c.is_ascii_graphic()))
            }
            "discord" if self.token.is_none() && s.len() <= 2048 => {
                let Some(path) = s
                    .strip_prefix("https://discord.com/api/")
                    .or_else(|| s.strip_prefix("https://discord.com:443/api/"))
                else {
                    return false;
                };
                match path.split('/').collect::<Vec<_>>().as_slice() {
                    ["webhooks", id, key] => decimal(id) && segment(key),
                    [v, "webhooks", id, key] => v.strip_prefix('v').is_some_and(decimal) && decimal(id) && segment(key),
                    _ => false,
                }
            }
            _ => false,
        }
    }
    pub async fn send(
        &self,
        connections: &Connections,
        id: Uuid,
        service: &str,
        expected: Option<&str>,
        message: &str,
        allowed: impl Future<Output = bool>,
    ) -> bool {
        if !self.valid(service) {
            return false;
        }
        let Some(connection) = connections.get(id) else { return false };
        let Some(sender) = connection.role(Role::Notifier).and_then(|r| r.downcast::<Sender>().ok()) else {
            return false;
        };
        if sender.origin.as_ref().map(Url::as_str) != expected || (service == "ntfy") != expected.is_some() {
            return false;
        }
        let mut call = if let Some(base) = &sender.origin {
            let mut url = base.clone();
            url.set_path(&self.destination);
            let mut call = Call::new(Method::POST, url);
            if let Some(token) = &self.token {
                let Ok(mut value) = format!("Bearer {token}").parse::<integrations::HeaderValue>() else {
                    return false;
                };
                value.set_sensitive(true);
                call.headers.insert("authorization", value);
            }
            call.body = Some(message.as_bytes().to_vec());
            call
        } else {
            let Ok(url) = Url::parse(&self.destination) else { return false };
            let mut call = Call::new(Method::POST, url);
            call.headers.insert("content-type", integrations::HeaderValue::from_static("application/json"));
            call.body =
                Some(serde_json::json!({"content":message,"allowed_mentions":{"parse":[]}}).to_string().into_bytes());
            call
        };
        call.follow_redirects = false;
        let http = sender.http.redacting(&Redactor::new([&Secret::new(call.url.path().to_owned())]));
        let answer = http.send_if(call.at_most(65536), allowed).await;
        // A rejected topic, webhook or token belongs to the destination.
        // It does not tell us that the service is down.
        let online = match &answer {
            Err(integrations::OutsideError::Forbidden { .. }) => return false,
            Ok(a) => !a.status.is_server_error(),
            Err(_) => false,
        };
        sender.online.store(online, Ordering::Relaxed);
        connections.report_health(id, &connection, health(online));
        answer.is_ok_and(|a| a.status.is_success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricted_destinations() {
        for bad in ["https://a@b", "http://example.org", "https://a/?q", "https://a/x/..", "https://a#x"] {
            assert!(origin(bad).is_none())
        }
        assert!(origin("https://example.org:9443/").is_some());
        let target = |s: &str| Target { destination: s.into(), token: None };
        for bad in ["", "../topic", "a?b", "a/b", "a\n"] {
            assert!(!target(bad).valid("ntfy"))
        }
        assert!(target("topic-1").valid("ntfy"));
        for bad in [
            "https://discord.com.evil/api/webhooks/1/key",
            "https://discord.com/api/vx/webhooks/1/key",
            "https://discord.com/api/webhooks/1/key?x",
        ] {
            assert!(!target(bad).valid("discord"))
        }
        assert!(target("https://discord.com/api/v10/webhooks/1/key_2").valid("discord"));
    }
}
