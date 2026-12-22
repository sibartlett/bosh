//! One outgoing mail server, independent of who wants to send mail.
//! Only the settings API and the server's environment can choose a host. Callers choose a template and
//! one recipient, never headers, credentials or transport options.

use context::Context;
use integrations::{
    BoxFuture, Budget, Config, Connection, ConnectionContext, ConnectionInfo, Connections, Health, Integration, Limits,
    OpenError, Opened, OutsideError, Permit, Priority, Reason, Role, RoleHandle, Secret, Secrets, Summary,
};
use lettre::{
    Address, Message,
    address::Envelope,
    message::header::ContentType,
    transport::smtp::{
        Error,
        authentication::{Credentials, DEFAULT_MECHANISMS},
        client::{AsyncSmtpConnection, TlsParameters},
        commands,
        extension::ClientId,
        response::Severity,
    },
};
use serde::Deserialize;
use serde_json::Value;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::time::timeout;
use uuid::Uuid;

/// How long to connect, sign in and address a message, and again to send it.
const WAIT: Duration = Duration::from_secs(12);
/// How long to wait for one of the connections allowed at once.
const SLOT_WAIT: Duration = Duration::from_secs(5);
/// How long each of the server's addresses may take to connect, so one that
/// never answers leaves time for the next.
const CONNECT_WAIT: Duration = Duration::from_secs(4);
/// How long to say goodbye once the outcome is known.
const QUIT_WAIT: Duration = Duration::from_secs(1);
/// How long the send and test limits look back.
pub const LIMITED_FOR: Duration = Duration::from_secs(60);
pub const ID: &str = "smtp";
/// The id of the mail server the server's environment sets, the same at
/// every start.
pub const CONFIGURED: Uuid = Uuid::from_u128(0x626f7368_736d_8470_8000_656e7669726f);
pub struct Smtp;

impl Integration for Smtp {
    fn id(&self) -> &'static str {
        ID
    }
    fn roles(&self) -> &'static [Role] {
        &[Role::Notifier]
    }
    fn config_schema(&self) -> schemars::Schema {
        schemars::json_schema!({
        "type":"object","additionalProperties":false,
        "required":["host","port","encryption","from","username","password"],
        "properties":{
        "host":{"type":"string"},"port":{"type":"integer","minimum":1,"maximum":65535},
        "encryption":{"type":"string","enum":["STARTTLS","TLS"]},"from":{"type":"string"},
        "username":{"type":"string","writeOnly":true},"password":{"type":"string","writeOnly":true}
        }
        })
    }
    fn limits(&self) -> Limits {
        Limits { at_once: 2, ..Limits::default() }
    }
    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let server = Server::new(config.parse().map_err(|_| invalid())?, secrets, cx.budget)
                .map_err(|e| OpenError::new(e.reason()))?;
            Ok(Opened { connection: Arc::new(Live(Arc::new(server))), summary: Summary::default() })
        })
    }
}

fn invalid() -> OpenError {
    OpenError::new(Failure::Invalid.reason())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    host: String,
    port: u16,
    encryption: Encryption,
    from: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Encryption {
    Starttls,
    Tls,
}

/// No provider text, message content or addresses cross this boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Invalid,
    Unavailable,
    AlreadyConnected,
    Limited,
    DnsDown,
    NameNotFound,
    Timeout,
    Connect,
    Encryption,
    SignIn,
    /// The server refused the connection.
    Refused,
    /// The server refused this message, its sender or its recipient.
    Rejected,
    /// The connection was lost once sending began: the server may have
    /// accepted the message.
    Unconfirmed,
    Storage,
}
impl Failure {
    pub fn reason(self) -> Reason {
        Reason::new(match self {
            Self::Invalid => "smtp.invalid",
            Self::Unavailable => "smtp.unavailable",
            Self::AlreadyConnected => "smtp.exists",
            Self::Limited => "rate_limited",
            Self::DnsDown => "dns_down",
            Self::NameNotFound => "name_not_found",
            Self::Timeout => "not_answering",
            Self::Connect => "cant_connect",
            Self::Encryption => "smtp.encryption",
            Self::SignIn => "smtp.sign_in",
            Self::Refused | Self::Rejected => "smtp.refused",
            Self::Unconfirmed => "smtp.unconfirmed",
            Self::Storage => "smtp.storage",
        })
    }
}
/// A failure to connect, encrypt or sign in.
fn classify(e: Error) -> Failure {
    if e.is_timeout() {
        Failure::Timeout
    } else if e.is_tls() || refused_certificate(&e) {
        Failure::Encryption
    } else if matches!(e.status().map(u16::from), Some(530 | 534 | 535 | 538)) {
        Failure::SignIn
    } else if e.status().is_some() {
        Failure::Refused
    } else {
        Failure::Connect
    }
}
/// lettre gives a failed TLS handshake as a connection's.
fn refused_certificate(e: &Error) -> bool {
    std::iter::successors(std::error::Error::source(e), |e| e.source())
        .filter_map(|e| e.downcast_ref::<std::io::Error>()?.get_ref())
        .any(|e| e.is::<rustls::Error>())
}

fn storage(err: impl std::fmt::Display) -> Failure {
    tracing::error!("the mail server's connection can't be read or written: {err}");
    Failure::Storage
}

pub fn valid_address(s: &str) -> bool {
    mailbox(s).is_ok()
}

/// A server's name, or an IPv4 address.
pub fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// What may be a username or password.
pub fn valid_credential(v: &str) -> bool {
    !v.trim().is_empty() && v.len() <= 1024 && !v.contains(char::is_control)
}

fn mailbox(s: &str) -> Result<Address, Failure> {
    if s.len() > 254
        || !s.is_ascii()
        || s.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b",;<>:".contains(&b))
        || s.matches('@').count() != 1
    {
        return Err(Failure::Invalid);
    }
    s.parse().map_err(|_| Failure::Invalid)
}

struct Live(Arc<Server>);
impl Connection for Live {
    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::Notifier).then(|| self.0.clone() as RoleHandle)
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        self.0.closed.store(true, Ordering::Release);
        Box::pin(std::future::ready(()))
    }
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move {
            // Beside the sends' connections: waiting for theirs would show a
            // busy server as one that isn't answering.
            let result = self.0.check().await;
            health(result).unwrap_or_else(|| Health::offline(Failure::Connect.reason()))
        })
    }
}

/// What a test or a send says about the server, if anything. A message it
/// refused reached a server that works.
fn health(result: Result<(), Failure>) -> Option<Health> {
    use Failure::*;
    match result {
        Ok(()) | Err(Rejected) => Some(Health::Online),
        Err(f @ (DnsDown | NameNotFound | Timeout | Connect | Encryption | SignIn | Refused)) => {
            Some(Health::offline(f.reason()))
        }
        Err(Invalid | Unavailable | AlreadyConnected | Limited | Unconfirmed | Storage) => None,
    }
}

struct Server {
    settings: Settings,
    from: Address,
    user: Secret,
    password: Secret,
    budget: Budget,
    closed: AtomicBool,
}
impl Server {
    fn new(settings: Settings, secrets: Secrets, budget: Budget) -> Result<Self, Failure> {
        if settings.port == 0 || !valid_host(&settings.host) {
            return Err(Failure::Invalid);
        }
        let credential =
            |name| secrets.get(name).filter(|s| valid_credential(s.expose())).cloned().ok_or(Failure::Invalid);
        Ok(Self {
            from: mailbox(&settings.from)?,
            settings,
            user: credential("username")?,
            password: credential("password")?,
            budget,
            closed: AtomicBool::new(false),
        })
    }
    /// Connects, encrypts and signs in.
    async fn connect(&self) -> Result<AsyncSmtpConnection, Failure> {
        // Looking up the system trust roots can read files.
        let host = self.settings.host.clone();

        let tls = tokio::task::spawn_blocking(move || {
            let builder = TlsParameters::builder(host);
            #[cfg(test)]
            let builder = builder.add_root_certificate(tests::root());
            builder.build()
        })
        .await
        .map_err(|_| Failure::Encryption)?
        .map_err(|_| Failure::Encryption)?;
        // A send may have waited for a permit or trust roots while the
        // administrator replaced or disconnected this server.
        if self.closed.load(Ordering::Acquire) {
            return Err(Failure::Unavailable);
        }
        let addresses = integrations::outside::addresses(&self.settings.host, self.settings.port).await.map_err(
            |err| match err {
                OutsideError::DnsDown => Failure::DnsDown,
                OutsideError::NameNotFound => Failure::NameNotFound,
                _ => Failure::Connect,
            },
        )?;
        let hello = ClientId::Domain(self.from.domain().to_owned());
        let (at_once, after) = match self.settings.encryption {
            Encryption::Tls => (Some(tls), None),
            Encryption::Starttls => (None, Some(tls)),
        };
        let mut connection =
            AsyncSmtpConnection::connect_tokio1(addresses.as_slice(), Some(CONNECT_WAIT), &hello, at_once, None)
                .await
                .map_err(classify)?;
        if let Some(tls) = after {
            if !connection.can_starttls() {
                goodbye(connection).await;
                return Err(Failure::Encryption);
            }
            connection.starttls(tls, &hello).await.map_err(classify)?;
        }
        if connection.server_info().get_auth_mechanism(DEFAULT_MECHANISMS).is_none() {
            goodbye(connection).await;
            return Err(Failure::SignIn);
        }
        let credentials = Credentials::new(self.user.expose().into(), self.password.expose().into());
        connection.auth(DEFAULT_MECHANISMS, &credentials).await.map_err(classify)?;
        Ok(connection)
    }
    async fn test(&self) -> Result<(), Failure> {
        let _permit = self.slot(Priority::Interactive).await?;
        self.check().await
    }
    /// One of the server's connections. Waiting for one says nothing about
    /// the server.
    async fn slot(&self, priority: Priority) -> Result<Permit, Failure> {
        self.budget.acquire_within(priority, SLOT_WAIT).await.ok_or(Failure::Limited)
    }
    async fn check(&self) -> Result<(), Failure> {
        let connection = timeout(WAIT, async {
            let mut connection = self.connect().await?;
            if connection.test_connected().await { Ok(connection) } else { Err(Failure::Connect) }
        })
        .await
        .map_err(|_| Failure::Timeout)??;
        goodbye(connection).await;
        Ok(())
    }
    async fn deliver(&self, message: Message, allowed: impl Future<Output = bool>) -> Result<(), Failure> {
        let _permit = self.slot(Priority::Background).await?;
        let (mut connection, addressed) = timeout(WAIT, async {
            if !allowed.await {
                return Err(Failure::Unavailable);
            }
            let mut connection = self.connect().await?;
            if self.closed.load(Ordering::Acquire) {
                return Err(Failure::Unavailable);
            }
            let addressed = address(&mut connection, message.envelope()).await;
            Ok((connection, addressed))
        })
        .await
        .map_err(|_| Failure::Timeout)??;
        if let Err(failure) = addressed {
            if failure == Failure::Rejected {
                goodbye(connection).await;
            }
            return Err(failure);
        }
        // From here the server may accept it, whatever we hear.
        match timeout(WAIT, connection.message(&message.formatted())).await {
            Ok(Ok(reply)) if reply.code().severity == Severity::PositiveCompletion => {
                goodbye(connection).await;
                Ok(())
            }
            Ok(Err(e)) if e.status().is_some() => Err(Failure::Rejected),
            _ => Err(Failure::Unconfirmed),
        }
    }
}

/// Everything before the message itself: nothing is accepted yet. Messages
/// and addresses are always ASCII, so no extension is needed.
async fn address(connection: &mut AsyncSmtpConnection, envelope: &Envelope) -> Result<(), Failure> {
    let refused = |e: Error| if e.status().is_some() { Failure::Rejected } else { classify(e) };
    connection.command(commands::Mail::new(envelope.from().cloned(), vec![])).await.map_err(refused)?;
    for to in envelope.to() {
        connection.command(commands::Rcpt::new(to.clone(), vec![])).await.map_err(refused)?;
    }
    let ready = connection.command(commands::Data).await.map_err(refused)?;
    // Another positive reply answers an earlier command: the message would
    // be read as commands.
    if ready.code().severity == Severity::PositiveIntermediate { Ok(()) } else { Err(Failure::Connect) }
}

/// A server slow to say goodbye doesn't change what happened before.
async fn goodbye(mut connection: AsyncSmtpConnection) {
    let _ = timeout(QUIT_WAIT, connection.abort()).await;
}

// Two bounded sliding windows. Replacing the connection doesn't reset either.
#[derive(Default)]
struct Window {
    // Keep only a per-window comparison key. An invitation can be used or
    // withdrawn long before another send prunes the window.
    recipients: RandomState,
    attempts: Vec<(Duration, Uuid, Option<u64>)>,
}
impl Window {
    fn take(&mut self, now: Duration, actor: Uuid, to: Option<String>) -> Result<(), Failure> {
        let to = to.map(|address| self.recipients.hash_one(address));
        self.attempts.retain(|(at, _, _)| now.saturating_sub(*at) < LIMITED_FOR);
        let (server, per_actor) = if to.is_some() { (60, 20) } else { (12, 5) };
        if self.attempts.len() >= server
            || self.attempts.iter().filter(|(_, a, _)| *a == actor).count() >= per_actor
            || (to.is_some() && self.attempts.iter().filter(|(_, _, r)| *r == to).count() >= 3)
        {
            return Err(Failure::Limited);
        }
        self.attempts.push((now, actor, to));
        Ok(())
    }
}

pub struct Mail {
    context: Context,
    connections: Connections,
    changes: tokio::sync::Mutex<()>,
    tests: Mutex<Window>,
    sends: Mutex<Window>,
}

impl Mail {
    pub fn new(context: Context, connections: Connections) -> Self {
        Self { context, connections, changes: Default::default(), tests: Default::default(), sends: Default::default() }
    }
    pub async fn configured(&self) -> Result<bool, Failure> {
        Ok(self.saved().await?.is_some())
    }

    async fn saved(&self) -> Result<Option<Uuid>, Failure> {
        self.connections.store().first_id(ID).await.map_err(storage)
    }
    fn server(&self, id: Uuid) -> Result<(Arc<dyn Connection>, Arc<Server>), Failure> {
        let connection = self.connections.get(id).ok_or(Failure::Unavailable)?;
        let server = connection.role(Role::Notifier).and_then(|s| s.downcast().ok()).ok_or(Failure::Unavailable)?;
        Ok((connection, server))
    }
    /// A saved test never takes overrides. Replacement requires both secrets
    /// again, even when only the host changes.
    pub async fn configure(
        &self,
        admin: Uuid,
        id: Option<Uuid>,
        settings: Option<Value>,
    ) -> Result<ConnectionInfo, Failure> {
        self.tests.lock().unwrap_or_else(PoisonError::into_inner).take(self.context.clock().elapsed(), admin, None)?;
        let _change = self.changes.lock().await;
        let saved = self.saved().await?;
        if saved != id {
            return Err(if id.is_none() { Failure::AlreadyConnected } else { Failure::Unavailable });
        }
        let Some(settings) = settings else {
            let id = saved.ok_or(Failure::Invalid)?;
            let (connection, server) = self.server(id)?;
            let result = server.test().await;
            self.report(id, &connection, result);
            result?;
            return self.connections.store().get(id).await.map_err(storage)?.ok_or(Failure::Unavailable);
        };
        let (config, secrets) =
            integrations::settings::complete(&Smtp.config_schema(), settings.clone()).map_err(|_| Failure::Invalid)?;
        let server = Server::new(
            config.parse().map_err(|_| Failure::Invalid)?,
            Secrets::new(secrets),
            Budget::new(self.context.clone(), Smtp.limits()),
        )?;
        server.test().await?;
        let store = self.connections.store();
        let info = match id {
            Some(id) => store.update(id, &Smtp, ID, Smtp.roles(), settings).await,
            None => store.create(&Smtp, ID, Smtp.roles(), settings).await,
        }
        .map_err(storage)?;
        self.connections.open(info.id).await.map_err(storage)?;
        Ok(info)
    }
    pub async fn disconnect(&self, id: Uuid) -> Result<(), Failure> {
        let _change = self.changes.lock().await;
        if self.saved().await? != Some(id) {
            return Err(Failure::Unavailable);
        }
        self.connections.store().delete(id).await.map_err(storage)?;
        self.connections.close(id).await;
        Ok(())
    }
    /// Each attempt, including a caller's retry, spends a slot. No automatic
    /// retry: a dropped reply after DATA can mean the message was accepted.
    pub async fn send(&self, actor: Uuid, to: &str, language: &str, template: Template) -> Result<(), Failure> {
        self.send_if(actor, to, language, template, std::future::ready(true)).await
    }

    /// Recheck a notification destination after waiting for SMTP.
    pub async fn send_if(
        &self,
        actor: Uuid,
        to: &str,
        language: &str,
        template: Template,
        allowed: impl Future<Output = bool>,
    ) -> Result<(), Failure> {
        let recipient = mailbox(to)?;
        let id = self.saved().await?.ok_or(Failure::Unavailable)?;
        let (connection, server) = self.server(id)?;
        self.sends.lock().unwrap_or_else(PoisonError::into_inner).take(
            self.context.clock().elapsed(),
            actor,
            Some(to.to_ascii_lowercase()),
        )?;
        let builder = Message::builder()
            .date(self.context.clock().now())
            .message_id(Some(format!("<{}@{}>", self.context.new_id(), server.from.domain())))
            .from(server.from.clone().into())
            .to(recipient.into());
        let message = match template {
            Template::Invitation { name, inviter, link, expires, access } => {
                let (subject, body) = invitation(language, &name, &inviter, &link, &expires, access);
                builder.subject(subject).multipart(body)
            }
            Template::Notice { title, body } => builder.subject(title).header(ContentType::TEXT_PLAIN).body(body),
            Template::Diagnostic => builder
                .subject(i18n::t(language, "mail.subject"))
                .header(ContentType::TEXT_PLAIN)
                .body(i18n::t(language, "mail.body")),
            Template::Verification { name, link } => {
                let (subject, body) = verification(language, &name, &link);
                builder.subject(subject).multipart(body)
            }
        }
        .map_err(|_| Failure::Invalid)?;
        let result = server.deliver(message, allowed).await;
        self.report(id, &connection, result);
        result
    }

    fn report(&self, id: Uuid, connection: &Arc<dyn Connection>, result: Result<(), Failure>) {
        if let Some(health) = health(result) {
            self.connections.report_health(id, connection, health);
        }
    }
}

/// Settings tests use NOOP and never send a message.
pub enum Template {
    Notice { title: String, body: String },
    Diagnostic,
    Invitation { name: String, inviter: String, link: String, expires: String, access: Access },
    Verification { name: String, link: String },
}

#[derive(Clone, Copy)]
pub enum Access {
    Home,
    Tailscale,
    Public,
}

fn invitation(
    language: &str,
    name: &str,
    inviter: &str,
    link: &str,
    expires: &str,
    access: Access,
) -> (String, lettre::message::MultiPart) {
    let title = i18n::t(language, "mail.inviteTitle");
    let intro = i18n::t_with(language, "mail.inviteIntro", &[("server", name), ("inviter", inviter)]);
    let action = i18n::t(language, "mail.inviteAction");
    let mut expiry = i18n::t_with(language, "mail.inviteExpiry", &[("date", expires)]);
    let hint = match access {
        Access::Home => Some("mail.inviteHome"),
        Access::Tailscale => Some("mail.inviteTail"),
        Access::Public => None,
    };
    if let Some(key) = hint {
        expiry.push(' ');
        expiry.push_str(&i18n::t(language, key));
    }
    let ignore = i18n::t(language, "mail.inviteIgnore");
    letter(language, link, title, &intro, &action, &expiry, &ignore)
}

fn verification(language: &str, name: &str, link: &str) -> (String, lettre::message::MultiPart) {
    let title = i18n::t(language, "mail.verify");
    let intro = i18n::t_with(language, "mail.intro", &[("server", name)]);
    let action = i18n::t(language, "mail.action");
    let expiry = i18n::t(language, "mail.expiry");
    let ignore = i18n::t(language, "mail.ignore");
    letter(language, link, title, &intro, &action, &expiry, &ignore)
}

fn letter(
    language: &str,
    link: &str,
    title: String,
    intro: &str,
    action: &str,
    expiry: &str,
    ignore: &str,
) -> (String, lettre::message::MultiPart) {
    let fallback = i18n::t(language, "mail.fallback");
    let plain = format!("{title}\n\n{intro}\n\n{action}: {link}\n\n{expiry}\n\n{ignore}");
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let intro = escape(intro);
    let link = escape(link);
    let html = format!(
        r#"<main style="max-width:560px;margin:auto;padding:32px;font:17px/1.5 sans-serif;color:#20452f">
        <strong>Bosh</strong><h1>{title}</h1><p>{intro}</p>
        <p style="margin:28px 0"><a href="{link}" style="padding:12px 22px;border-radius:28px;background:#20452f;color:white;text-decoration:none;font-weight:bold">{action}</a></p>
        <p>{expiry}</p><hr><p>{fallback}</p><a href="{link}" style="overflow-wrap:anywhere">{link}</a><p>{ignore}</p></main>"#
    );
    (title, lettre::message::MultiPart::alternative_plain_html(plain, html))
}

#[cfg(test)]
mod tests;
