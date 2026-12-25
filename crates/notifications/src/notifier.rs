//! The connection chooses the network boundary. A profile supplies only
//! credentials for that boundary, never headers or a redirect destination.
use crate::delivery::Outcome;
use integrations::{
    Answer, BoxFuture, Call, Config, Connection, ConnectionContext, Connections, Health, Integration, Method,
    OpenError, Opened, OutsideClient, OutsideError, Reason, Redactor, Role, RoleHandle, Secret, Secrets, StatusCode,
    Summary,
};
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use url::Url;
use utoipa::ToSchema;
use uuid::Uuid;

/// How long a message waits for the connection's budget. The worker sends
/// one at a time, so a service that says to slow down never holds up the
/// others.
const WAIT: Duration = Duration::from_secs(5);
/// How long a message may take to go, for the same reason.
const SEND_WAIT: Duration = Duration::from_secs(10);
const ANSWER_AT_MOST: usize = 64 * 1024;

/// How long a message waits after a `429` that gives no time.
const SLOWED_FOR: Duration = Duration::from_millis(crate::push::RETRY_AFTER.unsigned_abs());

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
    /// Answers without a topic or webhook: asked only after a send failed.
    check: Url,
    online: AtomicBool,
}
impl Sender {
    fn new(http: OutsideClient, origin: Option<Url>) -> Result<Self, OpenError> {
        // Neither needs a credential.
        let check = match &origin {
            Some(origin) => origin.join("v1/health"),
            None => Url::parse("https://discord.com/api/v10/gateway"),
        }
        .map_err(|_| OpenError::new(Reason::new("address_not_found")))?;
        Ok(Self { http, origin, check, online: AtomicBool::new(true) })
    }

    /// What an answer, or none, says about the service, if anything. A
    /// rejected topic, webhook or token belongs to the destination.
    fn found(&self, answer: &Result<Answer, OutsideError>) -> Option<Health> {
        let health = match answer {
            Ok(a) if a.status.is_server_error() => Health::offline(Reason::new("cant_connect")),
            Ok(_) => Health::Online,
            Err(OutsideError::Withdrawn | OutsideError::Busy) => return None,
            Err(err) => Health::offline(err.reason()),
        };
        self.online.store(health == Health::Online, Ordering::Relaxed);
        Some(health)
    }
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
                connection: Arc::new(Live(Arc::new(Sender::new(cx.http, origin)?))),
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
        Box::pin(async move {
            let sender = &self.0;
            if sender.online.load(Ordering::Relaxed) {
                return Health::Online;
            }
            let mut call = Call::get(sender.check.clone())
                .timeout(Duration::from_secs(20))
                .waiting_at_most(WAIT)
                .at_most(ANSWER_AT_MOST);
            call.follow_redirects = false;
            // Not asked while told to wait: nothing says it's back.
            let found = sender.found(&sender.http.send(call).await);
            found.unwrap_or_else(|| Health::offline(Reason::new("cant_connect")))
        })
    }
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
/// A message whose names Discord shows as written, not as its Markdown:
/// "M*A*S*H" would lose its stars.
fn plain(message: &str) -> String {
    let mut plain = String::with_capacity(message.len());
    for c in message.chars() {
        if matches!(c, '\\' | '*' | '_' | '~' | '`' | '|' | '[' | ']' | '<' | '>' | '#') {
            plain.push('\\');
        }
        plain.push(c);
    }
    plain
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
    ) -> Outcome {
        if !self.valid(service) {
            return Outcome::Failed;
        }
        let Some(connection) = connections.get(id) else { return Outcome::Failed };
        let Some(sender) = connection.role(Role::Notifier).and_then(|r| r.downcast::<Sender>().ok()) else {
            return Outcome::Failed;
        };
        if sender.origin.as_ref().map(Url::as_str) != expected || (service == "ntfy") != expected.is_some() {
            return Outcome::Failed;
        }
        let mut call = if let Some(base) = &sender.origin {
            let mut url = base.clone();
            url.set_path(&self.destination);
            let mut call = Call::new(Method::POST, url);
            if let Some(token) = &self.token {
                let Ok(mut value) = format!("Bearer {token}").parse::<integrations::HeaderValue>() else {
                    return Outcome::Failed;
                };
                value.set_sensitive(true);
                call.headers.insert("authorization", value);
            }
            call.body = Some(message.as_bytes().to_vec());
            call
        } else {
            let Ok(url) = Url::parse(&self.destination) else { return Outcome::Failed };
            let mut call = Call::new(Method::POST, url);
            call.headers.insert("content-type", integrations::HeaderValue::from_static("application/json"));
            call.body = Some(
                serde_json::json!({"content":plain(message),"allowed_mentions":{"parse":[]}}).to_string().into_bytes(),
            );
            call
        };
        call.follow_redirects = false;
        let http = sender.http.redacting(&Redactor::new([&Secret::new(call.url.path().to_owned())]));
        let call = call.at_most(ANSWER_AT_MOST).waiting_at_most(WAIT).timeout(SEND_WAIT);
        let answer = http.send_if(call, allowed).await;
        if let Some(health) = sender.found(&answer) {
            connections.report_health(id, &connection, health);
        }
        match answer {
            Ok(a) if a.status.is_success() => Outcome::Delivered,
            Ok(a) if a.status == StatusCode::TOO_MANY_REQUESTS => {
                Outcome::Later(http.budget().paused().unwrap_or(SLOWED_FOR))
            }
            Err(OutsideError::Busy) => Outcome::Later(http.budget().paused().unwrap_or(WAIT)),
            _ => Outcome::Failed,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use integrations::{Registry, SecretKey};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// ntfy without the rule that its address is https.
    struct Plain;
    impl Integration for Plain {
        fn id(&self) -> &'static str {
            "ntfy"
        }
        fn roles(&self) -> &'static [Role] {
            &[Role::Notifier]
        }
        fn config_schema(&self) -> schemars::Schema {
            schemars::json_schema!({"type":"object","properties":{"origin":{"type":"string"}}})
        }
        fn address(&self, config: &Config, _: &Secrets) -> Option<Url> {
            Url::parse(config.as_map().get("origin")?.as_str()?).ok()
        }
        fn open<'a>(
            &'a self,
            cx: ConnectionContext,
            config: Config,
            secrets: Secrets,
        ) -> BoxFuture<'a, Result<Opened, OpenError>> {
            let origin = self.address(&config, &secrets).unwrap();
            let sender = Sender::new(cx.http, Some(origin)).unwrap();
            Box::pin(
                async move { Ok(Opened { connection: Arc::new(Live(Arc::new(sender))), summary: Summary::default() }) },
            )
        }
    }

    /// Answers each request in turn, then refuses connections. Gives back
    /// what was asked for.
    async fn service(answers: &'static [&'static str]) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}/", socket.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let mut asked = Vec::new();
            for answer in answers {
                let (mut stream, _) = socket.accept().await.unwrap();
                let mut request = vec![0; 4096];
                let read = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                asked.push(request.lines().next().unwrap().to_owned());
                let answer = format!("HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
            asked
        });
        (origin, task)
    }

    async fn connected(origin: &str) -> (Connections, Uuid, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let mut registry = Registry::new();
        registry.register(Arc::new(Plain)).unwrap();
        let context = context::Context::system();
        let connections =
            Connections::new(context, db, registry, SecretKey::derive(&[1; 32]), dir.path().join("cache"));
        let settings = serde_json::json!({ "origin": origin });
        let id = connections.store().create(&Plain, "ntfy", Plain.roles(), settings).await.unwrap().id;
        connections.open(id).await.unwrap();
        (connections, id, dir)
    }

    async fn sent(connections: &Connections, id: Uuid, origin: &str) -> Outcome {
        let target = Target { destination: "topic".into(), token: None };
        target.send(connections, id, "ntfy", Some(origin), "A test", std::future::ready(true)).await
    }

    #[tokio::test]
    async fn a_failed_send_is_offline_only_until_the_service_answers() {
        let (origin, task) = service(&["500 Oops", "502 Bad Gateway", "200 OK", "404 Not Found"]).await;
        let (connections, id, _dir) = connected(&origin).await;
        let offline = || matches!(connections.health().get(id), Some(Health::Offline { .. }));
        // Working, it isn't asked.
        connections.check_health().await;
        assert_eq!(connections.health().get(id), Some(Health::Online));
        assert_eq!(sent(&connections, id, &origin).await, Outcome::Failed);
        assert!(offline());
        connections.check_health().await;
        assert!(offline(), "still down");
        connections.check_health().await;
        assert_eq!(connections.health().get(id), Some(Health::Online));
        assert_eq!(sent(&connections, id, &origin).await, Outcome::Failed);
        assert_eq!(connections.health().get(id), Some(Health::Online), "a refused topic isn't the service failing");
        let check = "GET /v1/health HTTP/1.1";
        assert_eq!(task.await.unwrap(), ["POST /topic HTTP/1.1", check, check, "POST /topic HTTP/1.1"]);
        assert_eq!(sent(&connections, id, &origin).await, Outcome::Failed);
        assert!(offline(), "nothing answers");
    }

    #[tokio::test]
    async fn a_service_that_says_to_slow_down_never_holds_up_the_worker() {
        let (origin, task) = service(&["429 Too Many Requests\r\nRetry-After: 600"]).await;
        let (connections, id, _dir) = connected(&origin).await;
        let degraded = || matches!(connections.health().get(id), Some(Health::Degraded { .. }));
        let first = sent(&connections, id, &origin).await;
        assert!(matches!(first, Outcome::Later(wait) if wait <= Duration::from_secs(600)), "{first:?}");
        assert!(degraded());
        task.await.unwrap();
        let next = tokio::time::timeout(Duration::from_secs(4), sent(&connections, id, &origin)).await.unwrap();
        assert!(matches!(next, Outcome::Later(wait) if wait > Duration::from_secs(500)), "{next:?}");
        connections.check_health().await;
        assert!(degraded());
    }

    #[tokio::test]
    async fn a_service_thats_down_and_says_when_to_come_back_stays_offline() {
        let (origin, task) = service(&["503 Service Unavailable\r\nRetry-After: 600"]).await;
        let (connections, id, _dir) = connected(&origin).await;
        assert_eq!(sent(&connections, id, &origin).await, Outcome::Failed);
        task.await.unwrap();
        connections.check_health().await;
        assert!(matches!(connections.health().get(id), Some(Health::Offline { .. })));
    }

    #[test]
    fn discord_shows_a_name_as_written() {
        assert_eq!(
            plain("1 new episode of M*A*S*H\nSpecial 1"),
            r"1 new episode of M\*A\*S\*H".to_owned() + "\nSpecial 1"
        );
        assert_eq!(plain(r"a_b [c](d) \"), r"a\_b \[c\](d) \\");
    }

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
