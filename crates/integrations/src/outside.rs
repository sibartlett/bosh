//! Requests to what's outside the server, made only through
//! [`OutsideClient`] ([integrations.md](../../../specs/integrations.md#outside-requests)):
//! bounded in time and size, with a generic user agent, counted against the
//! connection's budget, never reaching an address the connection may not
//! (followed redirects included), and with its secrets taken out of
//! everything it logs or says went wrong.

use std::error::Error as StdError;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::Duration;

use context::Context;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
pub use reqwest::header::HeaderValue;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, LOCATION, RANGE, RETRY_AFTER};
pub use reqwest::{Method, StatusCode};
use url::{Host, Url};

use crate::budget::{Budget, Priority};
use crate::health::Reason;
use crate::secrets::Redactor;

/// How long a connection may take to open.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a call may take, start to end, unless it says otherwise.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The largest answer a call reads, unless it says otherwise.
pub const ANSWER_AT_MOST: usize = 16 * 1024 * 1024;
/// Redirects followed for one call.
pub const REDIRECTS_AT_MOST: usize = 5;
/// What every request says it is: the program, never who runs it.
pub const USER_AGENT: &str = concat!("Bosh/", env!("CARGO_PKG_VERSION"));

/// The addresses a connection may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Set up with a public address: the internet only, never the local
    /// network or the server itself.
    Public,
    /// Set up with a local address (a tuner, a NAS): the local network and
    /// this computer too.
    Local,
    /// The local network and this computer only, never the internet: for
    /// plain HTTP, which may go no further (a sign-in provider's).
    Private,
}

impl Reach {
    pub fn allows(self, ip: IpAddr) -> bool {
        match self {
            Self::Public => is_public(ip),
            Self::Local => match ip.to_canonical() {
                IpAddr::V4(v4) => !(v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast()),
                IpAddr::V6(v6) => !(v6.is_unspecified() || v6.is_multicast()),
            },
            Self::Private => !is_public(ip) && Self::Local.allows(ip),
        }
    }

    /// The reach for a connection set up with `url`: local if its host is,
    /// or is a name for, an address that isn't public.
    pub async fn of(url: &Url) -> Result<Self, OutsideError> {
        let host = url.host().ok_or(OutsideError::BadAddress)?;
        let local = match host {
            Host::Ipv4(v4) => !is_public(IpAddr::V4(v4)),
            Host::Ipv6(v6) => !is_public(IpAddr::V6(v6)),
            Host::Domain(name) => {
                let mut addrs = lookup(name).await?;
                addrs.any(|addr| !is_public(addr.ip()))
            }
        };
        Ok(if local { Self::Local } else { Self::Public })
    }
}

/// Whether `ip` is on the public internet: not this computer, the local
/// network, or an address set aside for something else.
pub fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0                                   // this network
        || a == 10                             // private
        || a == 127                            // loopback
        || (a == 100 && (64..128).contains(&b)) // shared address space (CGNAT)
        || (a == 169 && b == 254)              // link-local
        || (a == 172 && (16..32).contains(&b))  // private
        || (a == 192 && b == 0 && c == 0)      // protocol assignments
        || (a == 192 && b == 0 && c == 2)      // documentation
        || (a == 192 && b == 168)              // private
        || (a == 198 && (18..20).contains(&b))  // benchmarking
        || (a == 198 && b == 51 && c == 100)   // documentation
        || (a == 203 && b == 0 && c == 113)    // documentation
        || a >= 224) // multicast, reserved, broadcast
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let embedded_v4 = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    if s[0] & 0xe000 != 0x2000 {
        // Outside global unicast (2000::/3): loopback, link-local, unique
        // local, multicast, and the rest.
        return s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0; 4] && is_public_v4(embedded_v4(s[6], s[7]));
    }
    match (s[0], s[1]) {
        (0x2001, 0x0db8) => false,                            // documentation
        (0x2001, 0x0000) => false,                            // Teredo: reaches anywhere
        (0x2001, b) if b < 0x0200 => false,                   // other protocol assignments
        (0x2002, _) => is_public_v4(embedded_v4(s[1], s[2])), // 6to4
        _ => true,
    }
}

/// A request reached for an address the connection may not reach.
#[derive(Debug)]
struct Forbidden;

impl fmt::Display for Forbidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an address this connection may not reach")
    }
}

impl StdError for Forbidden {}

/// The server's DNS, as its lookups find it.
struct Dns {
    down: AtomicBool,
    /// A lookup failed for it since the last recheck.
    in_the_way: AtomicBool,
}

impl Dns {
    const fn new() -> Self {
        Self { down: AtomicBool::new(false), in_the_way: AtomicBool::new(false) }
    }
}

/// Shared by every outside client in this server process.
static DNS: Dns = Dns::new();

pub fn dns_down() -> bool {
    DNS.down.load(Ordering::Relaxed)
}

/// A name that always resolves while DNS works.
const CHECK_NAME: &str = "example.com.";
/// How long a lookup and the check after it take in all, leaving time
/// within the connect deadline to connect.
const LOOKUP_WITHIN: Duration = Duration::from_secs(9);
/// How long a lookup may take before the check starts beside it. The
/// system asks its next DNS server only after five seconds, so with the
/// first one down both have to outlast that.
const CHECK_AFTER: Duration = Duration::from_secs(3);

async fn resolve(name: &str) -> Option<Vec<SocketAddr>> {
    let addresses: Vec<_> = tokio::net::lookup_host((name, 0)).await.ok()?.collect();
    Some(addresses).filter(|found| !found.is_empty())
}

async fn lookup(name: &str) -> Result<impl Iterator<Item = SocketAddr>, OutsideError> {
    classify(&DNS, resolve(name), resolve(CHECK_NAME)).await.map(Vec::into_iter)
}

/// Where `host` is, for an integration that opens its own connection (mail):
/// looked up as a request's is, so a DNS outage is told from a wrong name.
pub async fn addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, OutsideError> {
    Ok(lookup(host).await?.map(|addr| SocketAddr::new(addr.ip(), port)).collect())
}

async fn classify(
    dns: &Dns,
    answer: impl Future<Output = Option<Vec<SocketAddr>>>,
    check: impl Future<Output = Option<Vec<SocketAddr>>>,
) -> Result<Vec<SocketAddr>, OutsideError> {
    let mut checked = None;
    let found = tokio::time::timeout(LOOKUP_WITHIN, async {
        let (mut answer, mut check) = (pin!(answer), pin!(check));
        let found = match tokio::time::timeout(CHECK_AFTER, &mut answer).await {
            Ok(found) => found,
            Err(_) => tokio::select! {
                found = &mut answer => found,
                works = &mut check => {
                    checked = Some(works.is_some());
                    answer.await
                }
            },
        };
        if found.is_none() && checked.is_none() {
            checked = Some(check.await.is_some());
        }
        found
    })
    .await
    .unwrap_or_default();
    if let Some(addresses) = found {
        // A name on the local network, or in the hosts file, says nothing
        // about the DNS that finds the rest.
        if addresses.iter().any(|addr| is_public(addr.ip())) {
            dns.down.store(false, Ordering::Relaxed);
        }
        return Ok(addresses);
    }
    let works = checked == Some(true);
    dns.down.store(!works, Ordering::Relaxed);
    if !works {
        dns.in_the_way.store(true, Ordering::Relaxed);
    }
    Err(if works { OutsideError::NameNotFound } else { OutsideError::DnsDown })
}

/// Looks again while DNS is down: nothing else may be asking for a name,
/// and the notice would stay after it's back. Without internet access it's
/// never back, so it's also over once no lookup has failed for it since the
/// last recheck: each health check of a connection it affects does.
pub(crate) async fn recheck_dns() {
    recheck(&DNS, resolve(CHECK_NAME)).await;
}

async fn recheck(dns: &Dns, check: impl Future<Output = Option<Vec<SocketAddr>>>) {
    let in_the_way = dns.in_the_way.swap(false, Ordering::Relaxed);
    if !dns.down.load(Ordering::Relaxed) {
        return;
    }
    if !in_the_way || matches!(tokio::time::timeout(LOOKUP_WITHIN, check).await, Ok(Some(_))) {
        dns.down.store(false, Ordering::Relaxed);
    }
}

// Integrations translate HTTP errors into their own role errors. Keep the
// lookup reason for this open or health check, isolated from concurrent calls.
tokio::task_local! {
    static LOOKUP_REASON: std::cell::Cell<Option<&'static str>>;
}

pub(crate) async fn with_lookup_reason<T>(operation: impl Future<Output = T>) -> (T, Option<&'static str>) {
    LOOKUP_REASON
        .scope(std::cell::Cell::new(None), async {
            let result = operation.await;
            (result, LOOKUP_REASON.with(std::cell::Cell::get))
        })
        .await
}

/// Looks names up, keeping only the addresses the connection may reach.
struct Guarded {
    reach: Reach,
}

impl Resolve for Guarded {
    fn resolve(&self, name: Name) -> Resolving {
        let reach = self.reach;
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = lookup(&host).await?.filter(|addr| reach.allows(addr.ip())).collect();
            if addrs.is_empty() {
                return Err(Box::new(Forbidden) as Box<dyn StdError + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

/// Whether `url` may be asked for at all: http or https, and, for an
/// address given as it is, one the connection may reach. Names are checked
/// when they're looked up.
fn allowed(reach: Reach, url: &Url) -> Result<(), OutsideError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(OutsideError::BadAddress);
    }
    let ip = match url.host() {
        Some(Host::Ipv4(v4)) => IpAddr::V4(v4),
        Some(Host::Ipv6(v6)) => IpAddr::V6(v6),
        Some(Host::Domain(_)) => return Ok(()),
        None => return Err(OutsideError::BadAddress),
    };
    if reach.allows(ip) { Ok(()) } else { Err(OutsideError::Forbidden { host: ip.to_string() }) }
}

/// A request to make.
#[derive(Debug, Clone)]
pub struct Call {
    pub method: Method,
    pub url: Url,
    pub headers: HeaderMap,
    pub body: Option<Vec<u8>>,
    pub priority: Priority,
    pub timeout: Duration,
    /// How long it may wait for the budget's room, or as long as it takes.
    pub wait: Option<Duration>,
    pub at_most: usize,
    pub follow_redirects: bool,
}

impl Call {
    pub fn new(method: Method, url: Url) -> Self {
        Self {
            method,
            url,
            headers: HeaderMap::new(),
            body: None,
            priority: Priority::Background,
            timeout: CALL_TIMEOUT,
            wait: None,
            at_most: ANSWER_AT_MOST,
            follow_redirects: true,
        }
    }

    pub fn get(url: Url) -> Self {
        Self::new(Method::GET, url)
    }

    pub fn interactive(mut self) -> Self {
        self.priority = Priority::Interactive;
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Fails as [`OutsideError::Busy`], unsent, rather than wait longer for
    /// the budget: for a caller that has others to get to.
    pub fn waiting_at_most(mut self, wait: Duration) -> Self {
        self.wait = Some(wait);
        self
    }

    pub fn at_most(mut self, bytes: usize) -> Self {
        self.at_most = bytes;
        self
    }
}

/// An answer whose body comes as it's read ([`OutsideClient::stream`]).
pub struct Streamed {
    pub status: StatusCode,
    pub headers: HeaderMap,
    /// Where the answer came from, after redirects: what a playlist's
    /// addresses are read against.
    pub url: Url,
    pub body: futures_util::stream::BoxStream<'static, Result<bytes::Bytes, OutsideError>>,
}

impl fmt::Debug for Streamed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Streamed").field("status", &self.status).finish_non_exhaustive()
    }
}

/// An answer, read whole.
#[derive(Debug)]
pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    /// Where the answer came from, after redirects.
    pub url: Url,
    pub body: Vec<u8>,
}

/// A call that didn't get an answer. Says which host, with the
/// connection's secrets taken out, and never the address as a whole.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OutsideError {
    #[error("not an address the server can ask (it must be http or https, with a host)")]
    BadAddress,
    #[error("the server's DNS isn't answering")]
    DnsDown,
    #[error("the name couldn't be found")]
    NameNotFound,
    #[error("{host} is an address this connection may not reach")]
    Forbidden { host: String },
    /// What the caller checks just before sending no longer held.
    #[error("the request was withdrawn before it was sent")]
    Withdrawn,
    /// The budget had no room in the time the call may wait.
    #[error("the connection's budget has no room yet")]
    Busy,
    #[error("{host} didn't answer in time")]
    TimedOut { host: String },
    #[error("{host}'s answer is larger than {at_most} bytes")]
    TooLarge { host: String, at_most: usize },
    #[error("{host} redirected more than {REDIRECTS_AT_MOST} times")]
    TooManyRedirects { host: String },
    #[error("{host} redirected from https to plain http")]
    InsecureRedirect { host: String },
    #[error("{host}: {message}")]
    Failed { host: String, message: String },
}

impl OutsideError {
    /// Network failures can clear without changing the address.
    pub fn is_network_failure(&self) -> bool {
        matches!(self, Self::DnsDown | Self::NameNotFound | Self::TimedOut { .. } | Self::Failed { .. })
    }

    /// Why a connection whose call failed this way is offline.
    pub fn reason(&self) -> Reason {
        Reason::new(match self {
            Self::TimedOut { .. } => "not_answering",
            _ => self.lookup_reason().unwrap_or("cant_connect"),
        })
    }

    pub(crate) fn lookup_reason(&self) -> Option<&'static str> {
        match self {
            Self::DnsDown => Some("dns_down"),
            Self::NameNotFound => Some("name_not_found"),
            _ => None,
        }
    }
}

/// The one way integrations make HTTP requests. Cheap to clone; clones
/// share the connection's budget.
#[derive(Clone)]
pub struct OutsideClient {
    client: reqwest::Client,
    reach: Reach,
    budget: Budget,
    redactor: Arc<Redactor>,
    context: Context,
}

impl fmt::Debug for OutsideClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutsideClient").field("reach", &self.reach).finish_non_exhaustive()
    }
}

/// The TLS provider (ring) is installed once, for every client.
fn install_tls_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Another part may have installed one first: that's the one used.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

impl OutsideClient {
    pub fn new(context: Context, reach: Reach, budget: Budget, redactor: Redactor) -> Result<Self, OutsideError> {
        Self::build(context, reach, budget, redactor, |b| b)
    }

    /// A client that looks each name in `pins` up as its address,
    /// unchecked: for tests that stand a local server in for public ones.
    #[cfg(any(test, feature = "test-util"))]
    pub fn pinned(
        context: Context,
        reach: Reach,
        budget: Budget,
        redactor: Redactor,
        pins: &[(&str, SocketAddr)],
    ) -> Result<Self, OutsideError> {
        Self::build(context, reach, budget, redactor, |b| pins.iter().fold(b, |b, (name, addr)| b.resolve(name, *addr)))
    }

    /// A client [`pinned`](Self::pinned) that also trusts the certificates
    /// in `roots` (PEM): for tests against a real service in a container,
    /// with a certificate made for the test.
    #[cfg(any(test, feature = "test-util"))]
    pub fn trusting(
        context: Context,
        reach: Reach,
        budget: Budget,
        pins: &[(&str, SocketAddr)],
        roots: &[u8],
    ) -> Result<Self, OutsideError> {
        let failed = |err: reqwest::Error| OutsideError::Failed { host: String::new(), message: err.to_string() };
        let roots = reqwest::Certificate::from_pem_bundle(roots).map_err(failed)?;
        Self::build(context, reach, budget, Redactor::default(), |b| {
            let b = pins.iter().fold(b, |b, (name, addr)| b.resolve(name, *addr));
            roots.into_iter().fold(b, reqwest::ClientBuilder::add_root_certificate)
        })
    }

    fn build(
        context: Context,
        reach: Reach,
        budget: Budget,
        redactor: Redactor,
        extra: impl FnOnce(reqwest::ClientBuilder) -> reqwest::ClientBuilder,
    ) -> Result<Self, OutsideError> {
        install_tls_provider();
        let builder = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            // Redirects are followed here, in `exchange`, to check each
            // and decide what goes with it.
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            // A proxy would make the address checks meaningless.
            .no_proxy()
            .dns_resolver(Arc::new(Guarded { reach }));
        let client = extra(builder)
            .build()
            .map_err(|err| OutsideError::Failed { host: String::new(), message: err.without_url().to_string() })?;
        Ok(Self { client, reach, budget, redactor: Arc::new(redactor), context })
    }

    pub fn reach(&self) -> Reach {
        self.reach
    }

    /// The same client, sharing its connections and budget, taking what
    /// `redactor` names out of what it logs too, beside its own secrets:
    /// for an address that is itself a secret (a browser's push endpoint).
    pub fn redacting(&self, redactor: &Redactor) -> Self {
        Self { redactor: Arc::new(self.redactor.joined(redactor)), ..self.clone() }
    }

    pub fn budget(&self) -> &Budget {
        &self.budget
    }

    /// The context it was made with: its clock, for a caller's deadlines.
    pub fn context(&self) -> &Context {
        &self.context
    }

    fn host(&self, url: &Url) -> String {
        self.redactor.redact(url.host_str().unwrap_or_default())
    }

    /// Makes `call`, within the connection's budget, and reads its answer
    /// whole. A `429` or `503` is an answer, and slows the connection down
    /// as the service says.
    pub async fn send(&self, call: Call) -> Result<Answer, OutsideError> {
        self.send_if(call, std::future::ready(true)).await
    }

    /// Check permission after any wait for the connection's budget.
    pub async fn send_if(&self, call: Call, allowed_now: impl Future<Output = bool>) -> Result<Answer, OutsideError> {
        let _ = LOOKUP_REASON.try_with(|reason| reason.set(None));
        allowed(self.reach, &call.url)?;
        let _permit = match call.wait {
            Some(wait) => self.budget.acquire_within(call.priority, wait).await.ok_or(OutsideError::Busy)?,
            None => self.budget.acquire(call.priority).await,
        };
        if !allowed_now.await {
            return Err(OutsideError::Withdrawn);
        }
        let started = self.context.clock().elapsed();
        let result = match tokio::time::timeout(call.timeout, self.exchange(&call)).await {
            Ok(result) => result,
            Err(_) => Err(OutsideError::TimedOut { host: self.host(&call.url) }),
        };
        let ms = self.context.clock().elapsed().saturating_sub(started).as_millis();
        let (host, path) = (self.host(&call.url), self.redactor.redact(call.url.path()));
        match &result {
            Ok(answer) => {
                tracing::debug!(method = %call.method, host, path, status = answer.status.as_u16(), ms, "outside request")
            }
            Err(err) => tracing::debug!(method = %call.method, host, path, ms, "outside request failed: {err}"),
        }
        result
    }

    /// The call and the redirects it's sent on, each checked, read whole.
    async fn exchange(&self, call: &Call) -> Result<Answer, OutsideError> {
        let (mut response, host) = self.respond(call).await?;
        let status = response.status();
        let headers = response.headers().clone();
        let url = response.url().clone();
        if response.content_length().is_some_and(|len| len > call.at_most as u64) {
            return Err(OutsideError::TooLarge { host, at_most: call.at_most });
        }
        let mut answer = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|err| self.failed(&host, err))? {
            if answer.len() + chunk.len() > call.at_most {
                return Err(OutsideError::TooLarge { host, at_most: call.at_most });
            }
            answer.extend_from_slice(&chunk);
        }
        Ok(Answer { status, headers, url, body: answer })
    }

    /// Makes `call` within the connection's budget and gives its answer's
    /// body as it comes, for as long as it comes: a live stream, a guide
    /// too large to hold whole. The call's timeout is for its answer to
    /// start; its reader bounds the rest (how much, how long). The budget's
    /// room is given back once the answer starts, so a stream that runs for
    /// hours doesn't hold it.
    pub async fn stream(&self, call: Call) -> Result<Streamed, OutsideError> {
        let _ = LOOKUP_REASON.try_with(|reason| reason.set(None));
        allowed(self.reach, &call.url)?;
        let permit = self.budget.acquire(call.priority).await;
        let started = match tokio::time::timeout(call.timeout, self.respond(&call)).await {
            Ok(result) => result,
            Err(_) => Err(OutsideError::TimedOut { host: self.host(&call.url) }),
        };
        drop(permit);
        let (host, path) = (self.host(&call.url), self.redactor.redact(call.url.path()));
        let (response, host) = match started {
            Ok(started) => started,
            Err(err) => {
                tracing::debug!(method = %call.method, host, path, "outside stream failed: {err}");
                return Err(err);
            }
        };
        tracing::debug!(method = %call.method, host, path, status = response.status().as_u16(), "outside stream");
        let status = response.status();
        let headers = response.headers().clone();
        let url = response.url().clone();
        let client = self.clone();
        let body =
            futures_util::stream::try_unfold((response, client, host), |(mut response, client, host)| async move {
                match response.chunk().await {
                    Ok(Some(chunk)) => Ok(Some((chunk, (response, client, host)))),
                    Ok(None) => Ok(None),
                    Err(err) => Err(client.failed(&host, err)),
                }
            });
        Ok(Streamed { status, headers, url, body: Box::pin(body) })
    }

    /// Sends the call and follows its redirects, each checked, up to the
    /// answer's start: the answer, and its host as it may be logged.
    async fn respond(&self, call: &Call) -> Result<(reqwest::Response, String), OutsideError> {
        let (mut method, mut url, mut headers, mut body) =
            (call.method.clone(), call.url.clone(), call.headers.clone(), call.body.clone());
        let mut redirects = 0;
        loop {
            let host = self.host(&url);
            let mut request = self.client.request(method.clone(), url.clone()).headers(headers.clone());
            if let Some(body) = &body {
                request = request.body(body.clone());
            }
            let response = request.send().await.map_err(|err| self.failed(&host, err))?;
            let status = response.status();

            let location = response.headers().get(LOCATION).and_then(|l| l.to_str().ok());
            if call.follow_redirects
                && let (Some(next), true) = (location.and_then(|l| url.join(l).ok()), is_redirect(status))
            {
                redirects += 1;
                if redirects > REDIRECTS_AT_MOST {
                    return Err(OutsideError::TooManyRedirects { host });
                }
                if url.scheme() == "https" && next.scheme() == "http" {
                    return Err(OutsideError::InsecureRedirect { host });
                }
                allowed(self.reach, &next)?;
                // What the call sent for its own service (a key in a
                // header) goes to no other, but for the bytes it asks for,
                // which say nothing private.
                if next.origin() != url.origin() {
                    let range = headers.remove(RANGE);
                    headers.clear();
                    headers.extend(range.map(|range| (RANGE, range)));
                }
                if status == StatusCode::SEE_OTHER
                    || (matches!(status, StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND) && method == Method::POST)
                {
                    method = Method::GET;
                    body = None;
                    headers.remove(CONTENT_TYPE);
                    headers.remove(CONTENT_LENGTH);
                }
                url = next;
                continue;
            }

            if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE {
                self.budget.slow_down(retry_after(response.headers()));
            } else if status.is_success() {
                self.budget.went_well();
            }
            return Ok((response, host));
        }
    }

    /// What went wrong, in words that hold no address and no secret.
    fn failed(&self, host: &str, err: reqwest::Error) -> OutsideError {
        let host = host.to_owned();
        let mut source: Option<&(dyn StdError + 'static)> = Some(&err);
        while let Some(e) = source {
            if let Some(error) = e.downcast_ref::<OutsideError>() {
                let _ = LOOKUP_REASON.try_with(|reason| reason.set(error.lookup_reason()));
                return error.clone();
            }
            if e.is::<Forbidden>() {
                return OutsideError::Forbidden { host };
            }
            source = e.source();
        }
        if err.is_timeout() {
            return OutsideError::TimedOut { host };
        }
        let err = err.without_url();
        let mut message = err.to_string();
        let mut source = err.source();
        while let Some(e) = source {
            message.push_str(": ");
            message.push_str(&e.to_string());
            source = e.source();
        }
        OutsideError::Failed { host, message: self.redactor.redact(&message) }
    }
}

fn is_redirect(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

/// `Retry-After` in seconds; a date, or nothing, leaves the wait to grow.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let secs: u64 = headers.get(RETRY_AFTER)?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(address: &str) -> Option<Vec<SocketAddr>> {
        Some(vec![SocketAddr::new(ip(address), 0)])
    }

    #[tokio::test]
    async fn dns_is_checked_only_on_failure_and_a_public_address_or_the_check_clears_it() {
        let dns = Dns::new();
        for works in [false, true, false] {
            let check = async { works.then(|| found("1.1.1.1")).flatten() };
            let err = classify(&dns, async { None }, check).await.unwrap_err();
            assert_eq!(err, if works { OutsideError::NameNotFound } else { OutsideError::DnsDown });
            assert_ne!(dns.down.load(Ordering::Relaxed), works);
        }
        for (address, still) in [("192.168.1.20", true), ("1.1.1.1", false)] {
            let answer = classify(&dns, async { found(address) }, async { panic!("unexpected check") }).await;
            assert_eq!(answer.ok(), found(address));
            assert_eq!(dns.down.load(Ordering::Relaxed), still, "{address}");
        }
    }

    #[tokio::test]
    async fn a_recheck_ends_an_outage_thats_over_or_that_nothing_runs_into() {
        let dns = Dns::new();
        let fails = || async { classify(&dns, async { None }, async { None }).await.unwrap_err() };
        fails().await;
        recheck(&dns, async { None }).await;
        fails().await;
        recheck(&dns, async { None }).await;
        assert!(dns.down.load(Ordering::Relaxed), "lookups still fail");
        recheck(&dns, async { None }).await;
        assert!(!dns.down.load(Ordering::Relaxed), "none did since");
        fails().await;
        recheck(&dns, async { found("1.1.1.1") }).await;
        assert!(!dns.down.load(Ordering::Relaxed), "it's back");
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_lookup_is_waited_for_past_a_dead_dns_server() {
        let dns = Dns::new();
        let after = |seconds, answer: Option<Vec<SocketAddr>>| async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            answer
        };
        let public = || found("1.1.1.1");
        // The system's second DNS server answers after five seconds, and
        // what it says is taken without waiting for the check.
        for check in [1, 60] {
            let looked = classify(&dns, after(5, public()), after(check, public()));
            let answer = tokio::time::timeout(Duration::from_secs(6), looked).await.expect("in time");
            assert_eq!(answer.ok(), public());
        }
        // No such name, or no answer about it: DNS works for the check.
        for answer in [5, 60] {
            let looked = classify(&dns, after(answer, None), after(5, public())).await;
            assert_eq!(looked.unwrap_err(), OutsideError::NameNotFound);
            assert!(!dns.down.load(Ordering::Relaxed));
        }
        let looked = classify(&dns, after(60, public()), after(60, public()));
        let answer = tokio::time::timeout(CONNECT_TIMEOUT, looked).await.expect("within the connect deadline");
        assert_eq!(answer.unwrap_err(), OutsideError::DnsDown);
        assert!(dns.down.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn lookup_reason_survives_http_wrapping_only_for_the_failed_call() {
        struct Missing;
        impl Resolve for Missing {
            fn resolve(&self, _: Name) -> Resolving {
                Box::pin(async { Err(OutsideError::NameNotFound.into()) })
            }
        }
        let context = Context::system();
        let budget = Budget::new(context.clone(), crate::Limits::default());
        let client = OutsideClient::build(context, Reach::Public, budget, Redactor::default(), |builder| {
            builder.dns_resolver(Arc::new(Missing))
        })
        .unwrap();
        let missing = || client.send(Call::get(Url::parse("https://missing.invalid").unwrap()));
        let (result, reason) = with_lookup_reason(missing()).await;
        assert_eq!(result.unwrap_err(), OutsideError::NameNotFound);
        assert_eq!(reason, Some("name_not_found"));
        let (_, reason) = with_lookup_reason(async {
            let _ = missing().await;
            client.send(Call::get(Url::parse("http://127.0.0.1").unwrap())).await
        })
        .await;
        assert_eq!(reason, None);
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn public_means_the_internet_alone() {
        for public in ["1.1.1.1", "8.8.8.8", "2606:4700::1111", "2002:0808:0808::1", "64:ff9b::808:808"] {
            assert!(is_public(ip(public)), "{public}");
        }
        for not in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.1.1",
            "2002:c0a8:0101::1",
            "64:ff9b::7f00:1",
            "2001:db8::1",
            "2001::1",
        ] {
            assert!(!is_public(ip(not)), "{not}");
        }
    }

    #[test]
    fn local_reaches_the_local_network_and_this_computer() {
        for ok in ["127.0.0.1", "192.168.1.20", "::1", "1.1.1.1"] {
            assert!(Reach::Local.allows(ip(ok)), "{ok}");
        }
        for not in ["0.0.0.0", "224.0.0.1", "255.255.255.255", "::"] {
            assert!(!Reach::Local.allows(ip(not)), "{not}");
        }
    }

    #[test]
    fn only_http_and_https() {
        let url = |s: &str| Url::parse(s).unwrap();
        assert_eq!(allowed(Reach::Local, &url("file:///etc/passwd")), Err(OutsideError::BadAddress));
        assert!(allowed(Reach::Public, &url("https://example.com/")).is_ok());
        assert!(matches!(allowed(Reach::Public, &url("http://[::1]:80/")), Err(OutsideError::Forbidden { .. })));
    }

    #[test]
    fn retry_after_in_seconds() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "120".parse().unwrap());
        assert_eq!(retry_after(&headers), Some(Duration::from_secs(120)));
        headers.insert(RETRY_AFTER, "Wed, 21 Oct 2026 07:28:00 GMT".parse().unwrap());
        assert_eq!(retry_after(&headers), None);
    }
}
