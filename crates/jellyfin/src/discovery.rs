//! Answering Jellyfin apps that look for servers on the local network
//! ([jellyfin.md](../../../specs/jellyfin.md#discovery)): they broadcast
//! `who is JellyfinServer?` to UDP 7359, and a server answers the sender
//! with its address, id and name, as JSON.
//!
//! As Jellyfin's own server does it (`AutoDiscoveryHost`): one IPv4
//! socket on every address (Jellyfin has no IPv6 one); a datagram that
//! holds the words anywhere, in any case, is a question; the answer is
//! `{"Address", "Id", "Name", "EndpointAddress": null}`, the address being
//! the server's on the network the question came from. Beyond Jellyfin's:
//! only senders on the local network are answered, at most a few answers
//! a second, and the administrator can turn it off (Settings → Other
//! apps), which frees the port.
//!
//! The port may be another program's (a Jellyfin on the same computer):
//! then the server says so once, goes on without it, and tries again now
//! and then. Never a reason not to start.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use serde::Serialize;
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::Jellyfin;

/// The port Jellyfin's apps send their question to.
pub const PORT: u16 = 7359;
/// The question, matched anywhere in a datagram, in any case, as Jellyfin
/// matches it (`Contains`, `OrdinalIgnoreCase`; ASCII here, as the words
/// are).
const QUESTION: &[u8] = b"who is JellyfinServer?";
/// The most of a datagram read: a question is 22 bytes, and apps send it
/// alone. A longer datagram is cut here (or, on Windows, refused).
const DATAGRAM_AT_MOST: usize = 512;
/// How often a port another program has is tried again.
const RETRY_EVERY: Duration = Duration::from_secs(60);
/// How soon a setting that couldn't be read is read again.
pub const READ_AGAIN_AFTER: Duration = Duration::from_secs(5);
/// How long an answer may take (reading the server's name, finding its
/// address): past it, the question goes unanswered.
const ANSWER_WITHIN: Duration = Duration::from_secs(2);

/// Answers to everyone: at most this many at once, then this many a
/// second.
const ALL_BURST: u64 = 10;
const ALL_PER_SECOND: u64 = 5;
/// Answers to one address: at most this many at once, then this many a
/// second.
const SOURCE_BURST: u64 = 3;
const SOURCE_PER_SECOND: u64 = 1;
/// Ways back to an app looked for (each a socket bound and connected), for
/// answers or questions that get none: at most this many at once, then
/// this many a second.
const LOOKUP_BURST: u64 = 20;
const LOOKUP_PER_SECOND: u64 = 10;
/// Addresses whose answers are counted at most. Past it, addresses whose
/// allowance is whole again are forgotten, and a new one waits if none is.
const SOURCES_AT_MOST: usize = 256;

/// How discovery is set up.
#[derive(Clone, Copy)]
pub struct Options {
    /// The UDP port to listen on: [`PORT`], or 0 for any (tests).
    pub port: u16,
    /// Where the server's HTTP listens, as bound: the answer's address is
    /// on its port, and on its address unless that's every address.
    pub http: SocketAddr,
    /// Whether a sender is on the local network, and so answered.
    pub local: fn(IpAddr) -> bool,
    /// Whether HTTP's socket, on an IPv6 address, takes IPv6 alone
    /// (`IPV6_V6ONLY`): then `[::]` takes no IPv4, and apps asking over
    /// IPv4 couldn't reach it. Read with [`ipv6_only`].
    pub ipv6_only: bool,
    /// How soon a setting that couldn't be read is read again:
    /// [`READ_AGAIN_AFTER`], or less in tests.
    pub read_again_after: Duration,
}

impl Options {
    /// Jellyfin's port, answering the local network as the server tells
    /// it (`playback::network::local`: private, link-local, unique-local
    /// and loopback addresses), for a server listening at `http`.
    pub fn new(http: SocketAddr) -> Self {
        Self {
            port: PORT,
            http,
            local: playback::network::local,
            ipv6_only: cfg!(windows),
            read_again_after: READ_AGAIN_AFTER,
        }
    }
}

/// Whether `listener` takes IPv6 alone (`IPV6_V6ONLY`), as the system
/// set it: on by default on Windows, and on Linux with
/// `net.ipv6.bindv6only=1`. False for an IPv4 socket, or one that can't
/// say (then taken as both, as most systems' `[::]` is).
pub fn ipv6_only(listener: &tokio::net::TcpListener) -> bool {
    listener.local_addr().is_ok_and(|at| at.is_ipv6()) && socket2::SockRef::from(listener).only_v6().unwrap_or(false)
}

/// Whether discovery is answering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listening {
    /// Not started yet.
    Starting,
    /// Turned off in Settings → Other apps.
    Off,
    /// Answering, on this address.
    On(SocketAddr),
    /// Another program has the port: tried again every minute.
    PortTaken,
    /// The port can't be listened on for another reason: tried again
    /// every minute.
    Failed,
    /// The server listens on an IPv6 address alone, where Jellyfin's apps
    /// don't look (they ask over IPv4).
    NotOnIpv4,
}

/// Discovery, running: [`Jellyfin::discovery`].
pub struct Discovery {
    listening: watch::Receiver<Listening>,
    task: JoinHandle<()>,
}

impl Discovery {
    /// Whether it's answering, as it changes.
    pub fn listening(&self) -> watch::Receiver<Listening> {
        self.listening.clone()
    }

    /// Waits until it has stopped, after [`Jellyfin::stop`], `wait` at
    /// most.
    pub async fn stopped(self, wait: Duration) {
        if tokio::time::timeout(wait, self.task).await.is_err() {
            tracing::warn!("answering Jellyfin apps looking for servers didn't stop in time");
        }
    }
}

impl Jellyfin {
    /// Starts answering apps looking for servers (while it's on in
    /// Settings → Other apps) until [`Jellyfin::stop`]. Never fails: a
    /// port that can't be listened on is said in the log and in
    /// [`Discovery::listening`].
    pub fn discovery(&self, options: Options) -> Discovery {
        let (sender, listening) = watch::channel(Listening::Starting);
        let task = tokio::spawn(self.clone().discover(options, sender));
        Discovery { listening, task }
    }

    async fn discover(self, options: Options, listening: watch::Sender<Listening>) {
        let Some(at) = listen_address(options.http, options.port, options.ipv6_only) else {
            tracing::info!(
                http = %options.http,
                "Jellyfin apps can't find this server by themselves: they look over IPv4, and it listens on an \
                 IPv6 address alone"
            );
            listening.send_replace(Listening::NotOnIpv4);
            return;
        };
        let mut changes = self.inner.accounts.discovery_changes();
        let mut stopping = self.inner.stopping.subscribe();
        let mut socket: Option<UdpSocket> = None;
        let mut on = true;
        // The last failure to listen said in the log, so each kind is said
        // once, until listening works.
        let mut warned: Option<io::ErrorKind> = None;
        let mut changes_gone = false;
        // Whether the setting's last read failed, so a run of failures is
        // warned of once.
        let mut read_failed = false;
        let mut limits = Limits::default();
        let mut datagram = [0u8; DATAGRAM_AT_MOST];
        loop {
            // Seen before it's read, so a change while reading isn't missed.
            changes.borrow_and_update();
            let read = self.inner.accounts.discovery_on().await;
            match &read {
                Ok(now_on) => on = *now_on,
                Err(err) if read_failed => tracing::debug!("discovery's setting still can't be read: {err}"),
                Err(err) => tracing::warn!(
                    "whether to answer Jellyfin apps looking for servers can't be read, so it stays {}: {err}. \
                     Read again every few seconds",
                    if on { "on" } else { "off" }
                ),
            }
            read_failed = read.is_err();
            if !on {
                if socket.take().is_some() {
                    tracing::info!("stopped answering Jellyfin apps looking for servers: turned off");
                }
                listening.send_replace(Listening::Off);
            } else if socket.is_none() {
                match bind(at).await {
                    Ok(bound) => {
                        let local = bound.local_addr().unwrap_or(at);
                        tracing::info!(address = %local, "answering Jellyfin apps looking for servers");
                        listening.send_replace(Listening::On(local));
                        socket = Some(bound);
                        warned = None;
                    }
                    Err(err) => {
                        let taken = err.kind() == io::ErrorKind::AddrInUse;
                        if warned != Some(err.kind()) {
                            warn_unbound(at, &err);
                            warned = Some(err.kind());
                        }
                        listening.send_replace(if taken { Listening::PortTaken } else { Listening::Failed });
                    }
                }
            }
            // A setting that couldn't be read is read again soon; a port
            // that couldn't be listened on, now and then.
            let again_after = if read.is_err() {
                Some(options.read_again_after)
            } else if on && socket.is_none() {
                Some(RETRY_EVERY)
            } else {
                None
            };
            // Made once, so datagrams arriving don't put it off.
            let again = tokio::time::sleep(again_after.unwrap_or_default());
            let waits = again_after.is_some();
            tokio::pin!(again);
            loop {
                tokio::select! {
                    () = until_stopped(&mut stopping) => return,
                    changed = changes.changed(), if !changes_gone => {
                        // The accounts went: nothing changes it any more.
                        changes_gone = changed.is_err();
                        if !changes_gone {
                            break;
                        }
                    }
                    () = &mut again, if waits => break,
                    received = receive(socket.as_ref(), &mut datagram) => match received {
                        Ok((length, from)) => {
                            if let Some(bound) = &socket {
                                // Bounded, so a slow read of the server's
                                // name never holds up a stop or a change.
                                let answering = self.answer(bound, &options, &mut limits, &datagram[..length], from);
                                if tokio::time::timeout(ANSWER_WITHIN, answering).await.is_err() {
                                    tracing::debug!(%from, "a Jellyfin app looking for servers wasn't answered in time");
                                }
                            }
                        }
                        // Windows says an earlier answer's app had closed
                        // its socket (the ICMP "port unreachable" that came
                        // back, WSAECONNRESET) as an error of the next
                        // receive. Nothing is lost: the error stands for
                        // the ICMP alone, the next datagram is still there,
                        // and there's one at most for each answer sent,
                        // which the limits bound. Turning it off at the
                        // socket (SIO_UDP_CONNRESET) would need `unsafe`
                        // (`WSAIoctl`; neither socket2 nor tokio offers it)
                        // for no more than this; the test of an app gone
                        // before its answer runs on Windows in CI.
                        Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {
                            tracing::trace!("an app answered earlier had gone: {err}");
                        }
                        // Windows says a datagram was too long the same
                        // way; neither ends listening. A pause keeps an
                        // error that repeats from spinning.
                        Err(err) => {
                            tracing::debug!("a datagram on the discovery port can't be read: {err}");
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    },
                }
            }
        }
    }

    /// Answers `datagram` from `from` if it's the question, from the local
    /// network, within the limits.
    async fn answer(
        &self,
        socket: &UdpSocket,
        options: &Options,
        limits: &mut Limits,
        datagram: &[u8],
        from: SocketAddr,
    ) {
        if !(options.local)(from.ip()) || !is_question(datagram) {
            return;
        }
        if !limits.may(from.ip(), self.inner.context.clock().elapsed()) {
            tracing::debug!(%from, "a Jellyfin app looking for servers wasn't answered: too many questions");
            return;
        }
        // Finding the way back is limited of itself, so questions that get
        // no answer can't have it done without end.
        if !limits.may_look(self.inner.context.clock().elapsed()) {
            tracing::debug!(%from, "a Jellyfin app looking for servers wasn't answered: too many ways back looked for");
            return;
        }
        // Counted for everyone only once there's an answer: a question with
        // none spends its own address's allowance alone, so one address
        // can't use up everyone's lookups.
        let Some(host) = host_for(options.http, from).await else {
            tracing::debug!(%from, "a Jellyfin app looking for servers wasn't answered: no address it can reach");
            limits.spend_source(from.ip());
            return;
        };
        limits.spend(from.ip());
        let answer = Answer {
            address: format!("http://{}", SocketAddr::new(host, options.http.port())),
            id: self.server_id(),
            name: crate::users::server_name(self).await,
            endpoint_address: None,
        };
        let Ok(bytes) = serde_json::to_vec(&answer) else {
            return;
        };
        match socket.send_to(&bytes, from).await {
            Ok(_) => tracing::debug!(%from, address = answer.address, "answered a Jellyfin app looking for servers"),
            Err(err) => tracing::debug!(%from, "a Jellyfin app looking for servers can't be answered: {err}"),
        }
    }
}

/// The answer, as Jellyfin's `ServerDiscoveryInfo` is written: its names,
/// in its order, `EndpointAddress` always null.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Answer {
    address: String,
    id: String,
    name: String,
    endpoint_address: Option<String>,
}

/// Where discovery listens, for a server whose HTTP listens at `http`:
/// every IPv4 address, as broadcasts reach only a socket on every address
/// (on Linux), and the answer names the server's own; or the loopback
/// address alone, for a server listening there alone. None for an IPv6
/// address alone, which apps asking over IPv4 couldn't reach; that's every
/// IPv6 address too (`[::]`) on a socket that takes IPv6 alone
/// (`ipv6_only`: Windows', and Linux's with `bindv6only`).
fn listen_address(http: SocketAddr, port: u16, ipv6_only: bool) -> Option<SocketAddr> {
    match http.ip().to_canonical() {
        IpAddr::V4(ip) if ip.is_loopback() => Some(SocketAddr::new(IpAddr::V4(ip), port)),
        IpAddr::V6(ip) if !ip.is_unspecified() || ipv6_only => None,
        _ => Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)),
    }
}

/// Says in the log why discovery can't listen on `at`.
fn warn_unbound(at: SocketAddr, err: &io::Error) {
    if err.kind() == io::ErrorKind::AddrInUse {
        tracing::warn!(
            port = at.port(),
            "UDP port {} is another program's (Jellyfin's, perhaps), so Jellyfin apps can't find this server by \
             themselves; they can still be given its address. Tried again every minute",
            at.port()
        );
    } else {
        tracing::warn!(
            address = %at,
            "can't listen for Jellyfin apps looking for servers, so they can't find this server by themselves: \
             {err}. Tried again every minute"
        );
    }
}

/// A socket on `at`, without taking the port from a program that has it
/// (no `SO_REUSEADDR`, which on Windows would).
async fn bind(at: SocketAddr) -> io::Result<UdpSocket> {
    UdpSocket::bind(at).await
}

/// Returns once the server is stopping.
async fn until_stopped(stopping: &mut watch::Receiver<bool>) {
    let _ = stopping.wait_for(|&stop| stop).await;
}

/// The next datagram on `socket`; never, without one.
async fn receive(socket: Option<&UdpSocket>, into: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
    match socket {
        Some(socket) => socket.recv_from(into).await,
        None => std::future::pending().await,
    }
}

/// Whether `datagram` asks for Jellyfin servers.
fn is_question(datagram: &[u8]) -> bool {
    datagram.windows(QUESTION.len()).any(|window| window.eq_ignore_ascii_case(QUESTION))
}

/// The server's address for an app at `from`: the one HTTP listens on if
/// it's one address (loopback only for an app on this computer), else
/// this computer's address on the way to the app, that of the network the
/// question came in from. None when there's no address the app could
/// reach.
async fn host_for(http: SocketAddr, from: SocketAddr) -> Option<IpAddr> {
    let ip = http.ip().to_canonical();
    if !ip.is_unspecified() {
        return (!ip.is_loopback() || from.ip().is_loopback()).then_some(ip);
    }
    let local = route_from(from).await?;
    (!local.is_unspecified() && (!local.is_loopback() || from.ip().is_loopback())).then_some(local)
}

/// This computer's address on the way to `to`, as the system would send
/// from it: a UDP socket connected there, which sends nothing.
async fn route_from(to: SocketAddr) -> Option<IpAddr> {
    let any = match to {
        SocketAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        SocketAddr::V6(_) => SocketAddr::new(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED), 0),
    };
    let socket = UdpSocket::bind(any).await.ok()?;
    socket.connect(to).await.ok()?;
    Some(socket.local_addr().ok()?.ip().to_canonical())
}

/// Token buckets, in thousandths of an answer: one for everyone and one
/// for each address.
#[derive(Default)]
struct Limits {
    all: Option<Bucket>,
    sources: HashMap<IpAddr, Bucket>,
    lookups: Option<Bucket>,
}

#[derive(Clone, Copy)]
struct Bucket {
    /// Thousandths of an answer.
    tokens: u64,
    /// When it was last filled: the clock's elapsed time.
    at: Duration,
}

impl Bucket {
    fn full(burst: u64, at: Duration) -> Self {
        Self { tokens: burst * 1000, at }
    }

    /// Filled for the whole milliseconds since it last was, `per_second`
    /// answers a second, to `burst` at most. What's left of a millisecond
    /// counts at the next fill, so questions less than one apart still
    /// fill it.
    fn fill(&mut self, now: Duration, burst: u64, per_second: u64) {
        let ms = u64::try_from(now.saturating_sub(self.at).as_millis()).unwrap_or(u64::MAX);
        self.tokens = self.tokens.saturating_add(ms.saturating_mul(per_second));
        self.at = self.at.saturating_add(Duration::from_millis(ms));
        if self.tokens >= burst * 1000 {
            self.tokens = burst * 1000;
            self.at = self.at.max(now);
        }
    }

    fn has_one(&self) -> bool {
        self.tokens >= 1000
    }
}

impl Limits {
    /// Whether `source` may be answered at `now`; if so, counted.
    #[cfg(test)]
    fn allow(&mut self, source: IpAddr, now: Duration) -> bool {
        let may = self.may(source, now);
        if may {
            self.spend(source);
        }
        may
    }

    /// Whether `source` may be answered at `now`: [`Limits::spend`] counts
    /// the answer once it's sent.
    fn may(&mut self, source: IpAddr, now: Duration) -> bool {
        let all = self.all.get_or_insert(Bucket::full(ALL_BURST, now));
        all.fill(now, ALL_BURST, ALL_PER_SECOND);
        if !all.has_one() {
            return false;
        }
        if self.sources.len() >= SOURCES_AT_MOST && !self.sources.contains_key(&source) {
            self.sources.retain(|_, bucket| {
                bucket.fill(now, SOURCE_BURST, SOURCE_PER_SECOND);
                bucket.tokens < SOURCE_BURST * 1000
            });
            if self.sources.len() >= SOURCES_AT_MOST {
                return false;
            }
        }
        let bucket = self.sources.entry(source).or_insert(Bucket::full(SOURCE_BURST, now));
        bucket.fill(now, SOURCE_BURST, SOURCE_PER_SECOND);
        bucket.has_one()
    }

    /// Whether the way back to an app may be looked for at `now`; if so,
    /// counted.
    fn may_look(&mut self, now: Duration) -> bool {
        let bucket = self.lookups.get_or_insert(Bucket::full(LOOKUP_BURST, now));
        bucket.fill(now, LOOKUP_BURST, LOOKUP_PER_SECOND);
        if !bucket.has_one() {
            return false;
        }
        bucket.tokens -= 1000;
        true
    }

    /// Counts a question from `source` that got no answer: its own
    /// allowance alone.
    fn spend_source(&mut self, source: IpAddr) {
        if let Some(bucket) = self.sources.get_mut(&source) {
            bucket.tokens = bucket.tokens.saturating_sub(1000);
        }
    }

    /// Counts an answer to `source`, which [`Limits::may`] allowed.
    fn spend(&mut self, source: IpAddr) {
        self.spend_source(source);
        if let Some(all) = &mut self.all {
            all.tokens = all.tokens.saturating_sub(1000);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_is_found_in_any_case_anywhere() {
        assert!(is_question(b"who is JellyfinServer?"));
        assert!(is_question(b"WHO IS JELLYFINSERVER?"));
        assert!(is_question(b"  who is jellyfinserver?\n"));
        assert!(is_question(b"\xff\xfewho is JellyfinServer? and more"));
        assert!(!is_question(b"who is JellyfinServer"));
        assert!(!is_question(b"who is EmbyServer?"));
        assert!(!is_question(b""));
    }

    #[test]
    fn where_it_listens() {
        let at = |http: &str| listen_address(http.parse().unwrap(), PORT, false);
        assert_eq!(at("0.0.0.0:2674"), Some("0.0.0.0:7359".parse().unwrap()));
        assert_eq!(at("[::]:2674"), Some("0.0.0.0:7359".parse().unwrap()), "both");
        assert_eq!(listen_address("[::]:2674".parse().unwrap(), PORT, true), None, "IPv6 alone");
        let ipv4 = listen_address("0.0.0.0:2674".parse().unwrap(), PORT, true);
        assert_eq!(ipv4, Some("0.0.0.0:7359".parse().unwrap()), "IPv6 alone says nothing of IPv4");
        assert_eq!(at("[::ffff:127.0.0.1]:2674"), Some("127.0.0.1:7359".parse().unwrap()));
        assert_eq!(at("192.168.1.10:2674"), Some("0.0.0.0:7359".parse().unwrap()));
        assert_eq!(at("127.0.0.1:2674"), Some("127.0.0.1:7359".parse().unwrap()));
        assert_eq!(at("[::ffff:192.168.1.10]:2674"), Some("0.0.0.0:7359".parse().unwrap()));
        assert_eq!(at("[fd00::10]:2674"), None);
        assert_eq!(at("[::1]:2674"), None);
    }

    #[tokio::test]
    async fn the_address_is_one_the_app_can_reach() {
        let from_lan: SocketAddr = "192.168.1.20:50000".parse().unwrap();
        let from_here: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let one = "192.168.1.10:2674".parse().unwrap();
        assert_eq!(host_for(one, from_lan).await, Some("192.168.1.10".parse().unwrap()));
        let loopback = "127.0.0.1:2674".parse().unwrap();
        assert_eq!(host_for(loopback, from_lan).await, None, "an app elsewhere can't reach loopback");
        assert_eq!(host_for(loopback, from_here).await, Some("127.0.0.1".parse().unwrap()));
        let every = "0.0.0.0:2674".parse().unwrap();
        assert_eq!(host_for(every, from_here).await, Some("127.0.0.1".parse().unwrap()));
        if let Some(host) = host_for(every, from_lan).await {
            assert!(!host.is_unspecified() && !host.is_loopback(), "{host}");
        }
    }

    #[test]
    fn the_local_network() {
        for local in ["192.168.1.20", "10.0.0.5", "172.16.3.4", "169.254.1.1", "127.0.0.1", "fd00::1", "fe80::1"] {
            assert!(playback::network::local(local.parse().unwrap()), "{local}");
        }
        for public in ["8.8.8.8", "100.64.0.1", "2001:db8::1", "255.255.255.255", "0.0.0.0"] {
            assert!(!playback::network::local(public.parse().unwrap()), "{public}");
        }
    }

    #[test]
    fn answers_are_limited_for_each_address_and_for_all() {
        let mut limits = Limits::default();
        let one: IpAddr = "192.168.1.20".parse().unwrap();
        let start = Duration::from_secs(100);
        let answered = (0..10).filter(|_| limits.allow(one, start)).count();
        assert_eq!(answered, 3, "an address's burst");
        assert!(!limits.allow(one, start + Duration::from_millis(999)));
        assert!(limits.allow(one, start + Duration::from_secs(1)), "one a second after");

        let mut limits = Limits::default();
        let answered = (0..40u8).filter(|n| limits.allow(IpAddr::V4(Ipv4Addr::new(10, 0, 0, *n)), start)).count();
        assert_eq!(answered, 10, "everyone's burst");
        let later = start + Duration::from_secs(1);
        let answered = (40..80u8).filter(|n| limits.allow(IpAddr::V4(Ipv4Addr::new(10, 0, 0, *n)), later)).count();
        assert_eq!(answered, 5, "then five a second");
    }

    #[test]
    fn questions_less_than_a_millisecond_apart_still_fill_the_buckets() {
        let mut limits = Limits::default();
        let one: IpAddr = "192.168.1.20".parse().unwrap();
        let start = Duration::from_secs(100);
        // One address asks every 100 µs for 10 s: it's answered three
        // times, then once a second, and everyone's allowance fills.
        let mut answered = 0;
        for n in 0..100_000u32 {
            if limits.allow(one, start + Duration::from_micros(100) * n) {
                answered += 1;
            }
        }
        assert!((12..=13).contains(&answered), "{answered}");
        let later = start + Duration::from_secs(10);
        let others = (0..20u8).filter(|n| limits.allow(IpAddr::V4(Ipv4Addr::new(10, 0, 0, *n)), later)).count();
        assert_eq!(others, 10, "everyone else's burst is whole again");
    }

    #[test]
    fn a_question_not_answered_spends_nothing() {
        let mut limits = Limits::default();
        let one: IpAddr = "192.168.1.20".parse().unwrap();
        let start = Duration::from_secs(100);
        // Asked often, with no address to answer with: its own allowance
        // alone is counted, never everyone's.
        let unanswered = (0..20)
            .filter(|_| {
                limits.may(one, start) && {
                    limits.spend_source(one);
                    true
                }
            })
            .count();
        assert_eq!(unanswered, 3);
        let others = (0..20u8).filter(|n| limits.allow(IpAddr::V4(Ipv4Addr::new(10, 0, 0, *n)), start)).count();
        assert_eq!(others, 10, "everyone's burst is whole");
        // Looking for the way back is limited of itself.
        assert_eq!((0..40).filter(|_| limits.may_look(start)).count(), 20);
        assert!(limits.may_look(start + Duration::from_millis(100)), "ten a second");
    }

    #[tokio::test]
    async fn a_listener_says_whether_it_takes_ipv6_alone() {
        let ipv4 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        assert!(!ipv6_only(&ipv4));
        let socket = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::STREAM, None).unwrap();
        let Ok(()) = socket.set_only_v6(true) else { return };
        // Hosts without IPv6 can't bind it.
        if socket.bind(&"[::1]:0".parse::<SocketAddr>().unwrap().into()).is_err() {
            return;
        }
        socket.listen(1).unwrap();
        socket.set_nonblocking(true).unwrap();
        let alone = tokio::net::TcpListener::from_std(socket.into()).unwrap();
        assert!(ipv6_only(&alone));
    }

    #[test]
    fn addresses_counted_are_bounded() {
        let mut limits = Limits::default();
        let start = Duration::from_secs(100);
        for n in 0..SOURCES_AT_MOST {
            let ip = IpAddr::V6(std::net::Ipv6Addr::from(0xfd00_u128 << 112 | n as u128));
            // Each its own second, past everyone's limit.
            assert!(limits.allow(ip, start + Duration::from_secs(n as u64)));
        }
        let at = start + Duration::from_secs(SOURCES_AT_MOST as u64);
        let new = IpAddr::V4(Ipv4Addr::new(10, 9, 9, 9));
        assert!(limits.allow(new, at), "whole allowances are forgotten for a new address");
        assert!(limits.sources.len() < SOURCES_AT_MOST);
    }
}
