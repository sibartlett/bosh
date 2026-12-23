//! Serving a router over HTTP/1, as `axum::serve` does, but with header
//! names written title-cased (`Content-Length`, not `content-length`):
//! older Samsung TVs read a file's size only from `Content-Length` or
//! `Content-Range` written with capitals, and refuse every seek in a file
//! whose size they don't know (specs/ops.md#ports).
//! `axum::serve` doesn't let its connections be set up that way.
//!
//! Connections open at once are capped, from each network on the internet
//! and in all (ops.md#connections).

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::ConnectInfo;
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tower::ServiceExt;

/// The address of this server a connection arrived at, beside its
/// peer's (`ConnectInfo<SocketAddr>`): signing in with Tailscale takes
/// only a connection that arrived at the server's own tailnet address
/// (accounts.md#tailscale).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalAddress(pub SocketAddr);

/// How long a client has to send a request's head: the first, or the
/// next on a connection kept open.
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);

/// The connections open at once a listener takes.
#[derive(Debug, Clone, Copy)]
struct Caps {
    from_a_network: usize,
    from_outside: usize,
    in_all: usize,
}

/// From one network on the internet, far more than a household away from
/// home sharing an address uses (each browser keeps six or so, and each
/// stream, event stream and socket one), far fewer than would starve
/// everyone else; from the internet in all, leaving the home room; and in
/// all, from anywhere, so a flood through a proxy nearby that isn't named
/// can't use up the server's file handles either.
const CAPS: Caps = Caps { from_a_network: 256, from_outside: 4096, in_all: 16_384 };

/// Where a connection's peer is, for the caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// Nearby (this computer, a local network, a tailnet): in all alone,
    /// so a home's TVs, casting and players are held by nothing from the
    /// internet.
    Home,
    /// A proxy the owner named, whose connections are its clients': from
    /// the internet in all, not by network.
    NamedProxy,
    /// On the internet: by its network, from the internet in all, and in
    /// all.
    Outside,
}

impl Peer {
    /// By the address alone: nearby is home, the rest outside.
    pub fn by_address(ip: IpAddr) -> Self {
        if proxies::nearby(ip) { Self::Home } else { Self::Outside }
    }
}

/// Serves `router` on `listener` until `until`; then stops taking
/// connections, lets the requests in progress finish, and returns once
/// every connection is closed. Each request carries the address it came
/// from as `ConnectInfo<SocketAddr>`, and the one it arrived at as
/// [`LocalAddress`]. A connection past the caps is closed as it comes, as
/// `peer_is` says where it's from ([`Peer`]): from a network on the
/// internet, and from the internet in all.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    until: impl Future<Output = ()> + Send + 'static,
    peer_is: impl Fn(IpAddr) -> Peer + Send + 'static,
) -> io::Result<()> {
    serve_with(listener, router, until, HEADER_TIMEOUT, peer_is, CAPS).await
}

async fn serve_with(
    listener: TcpListener,
    router: Router,
    until: impl Future<Output = ()> + Send + 'static,
    header_timeout: Duration,
    peer_is: impl Fn(IpAddr) -> Peer + Send + 'static,
    caps: Caps,
) -> io::Result<()> {
    // Canceled on the stop: each connection then finishes what it has.
    let stop = CancellationToken::new();
    let connections = TaskTracker::new();
    let open = Open::new(caps);
    tokio::pin!(until);
    loop {
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) => {
                    if !is_connection_error(&err) {
                        // Out of file descriptors, most likely: wait
                        // for some to close, as `axum::serve` does.
                        tracing::warn!("can't take a connection: {err}");
                        tokio::select! {
                            () = tokio::time::sleep(Duration::from_secs(1)) => {}
                            () = &mut until => break,
                        }
                    }
                    continue;
                }
            },
            () = &mut until => break,
        };
        let Some(admitted) = open.admit(peer_is(peer.ip()), peer.ip()) else {
            // Closed as it came: dropped.
            continue;
        };
        let router = router.clone();
        let stop = stop.clone();
        let local = stream.local_addr().ok().map(LocalAddress);
        // Counted while the stream is open: through an upgrade too (a
        // socket), which takes the stream out of this task.
        let stream = CountedStream { stream, _admitted: admitted };
        connections.spawn(async move {
            let service = hyper::service::service_fn(move |mut request: hyper::Request<Incoming>| {
                request.extensions_mut().insert(ConnectInfo(peer));
                if let Some(local) = local {
                    request.extensions_mut().insert(local);
                }
                router.clone().oneshot(request)
            });
            let connection = hyper::server::conn::http1::Builder::new()
                // A request's head comes within its time, or the
                // connection's let go, as Pley's are.
                .timer(TokioTimer::new())
                .header_read_timeout(header_timeout)
                .title_case_headers(true)
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades();
            tokio::pin!(connection);
            tokio::select! {
                result = connection.as_mut() => log_end(result, peer),
                () = stop.cancelled() => {
                    connection.as_mut().graceful_shutdown();
                    log_end(connection.await, peer);
                }
            }
        });
    }
    drop(listener);
    stop.cancel();
    connections.close();
    connections.wait().await;
    Ok(())
}

/// The connections open now, in all and from each network, under their
/// caps.
#[derive(Clone)]
struct Open(Arc<(Caps, Mutex<Counts>)>);

#[derive(Default)]
struct Counts {
    in_all: usize,
    from_outside: usize,
    by_network: HashMap<IpAddr, usize>,
    /// Whether each cap has been said in the log this run: once each.
    said_network: bool,
    said_outside: bool,
    said_in_all: bool,
}

impl Open {
    fn new(caps: Caps) -> Self {
        Self(Arc::new((caps, Mutex::default())))
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.0.1.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a connection from `ip`, which is where `peer` says, until
    /// what's given is dropped; none past a cap. An outside peer counts by
    /// its network: an IPv4 address, or an IPv6 address's /64 (one home's,
    /// which it may rotate through).
    fn admit(&self, peer: Peer, ip: IpAddr) -> Option<Admitted> {
        let outside = match peer {
            Peer::Home => None,
            Peer::NamedProxy => Some(None),
            Peer::Outside => Some(Some(addresses::client_network(ip))),
        };
        let caps = self.0.0;
        let mut counts = self.counts();
        if counts.in_all >= caps.in_all {
            if !std::mem::replace(&mut counts.said_in_all, true) {
                tracing::warn!(
                    "{} connections are open, the most the server takes at once: new ones are closed until some end",
                    caps.in_all
                );
            }
            return None;
        }
        if outside.is_some() && counts.from_outside >= caps.from_outside {
            if !std::mem::replace(&mut counts.said_outside, true) {
                tracing::warn!(
                    "{} connections from the internet are open, the most it may have at once: new ones from there are closed until some end",
                    caps.from_outside
                );
            }
            return None;
        }
        if let Some(Some(network)) = outside {
            let from = counts.by_network.get(&network).copied().unwrap_or_default();
            if from >= caps.from_a_network {
                if !std::mem::replace(&mut counts.said_network, true) {
                    tracing::warn!(
                        %network,
                        "{} connections are open from one network on the internet, the most it may have: new ones are closed until some end; behind a reverse proxy, trust it (Settings → Network, or trusted_proxies)",
                        caps.from_a_network
                    );
                }
                return None;
            }
            counts.by_network.insert(network, from + 1);
        }
        counts.in_all += 1;
        if outside.is_some() {
            counts.from_outside += 1;
        }
        Some(Admitted { open: self.clone(), outside })
    }
}

/// A connection's stream, counted until it's dropped.
struct CountedStream {
    stream: tokio::net::TcpStream,
    _admitted: Admitted,
}

impl tokio::io::AsyncRead for CountedStream {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for CountedStream {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> std::task::Poll<io::Result<usize>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}

/// A connection taken, counted in all until it's dropped; from the
/// internet too when `outside`, and by the network in it.
struct Admitted {
    open: Open,
    outside: Option<Option<IpAddr>>,
}

impl Drop for Admitted {
    fn drop(&mut self) {
        let mut counts = self.open.counts();
        counts.in_all = counts.in_all.saturating_sub(1);
        let Some(network) = self.outside else { return };
        counts.from_outside = counts.from_outside.saturating_sub(1);
        if let Some(network) = network
            && let Some(from) = counts.by_network.get_mut(&network)
        {
            *from = from.saturating_sub(1);
            if *from == 0 {
                counts.by_network.remove(&network);
            }
        }
    }
}

fn log_end(result: Result<(), hyper::Error>, peer: SocketAddr) {
    if let Err(err) = result {
        tracing::trace!("a connection from {peer} ended: {err}");
    }
}

/// Errors of one connection (it went before it was taken), not of the
/// listener.
fn is_connection_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Serves `router` until the sender's sent to.
    async fn start(
        router: Router,
    ) -> (SocketAddr, tokio::sync::oneshot::Sender<()>, tokio::task::JoinHandle<io::Result<()>>) {
        start_with(router, HEADER_TIMEOUT, CAPS).await
    }

    async fn start_with(
        router: Router,
        header_timeout: Duration,
        caps: Caps,
    ) -> (SocketAddr, tokio::sync::oneshot::Sender<()>, tokio::task::JoinHandle<io::Result<()>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let serving = tokio::spawn(serve_with(
            listener,
            router,
            async move {
                let _ = stopped.await;
            },
            header_timeout,
            |_| Peer::Outside,
            caps,
        ));
        (addr, stop, serving)
    }

    async fn answer(router: Router, request: &str) -> String {
        let (addr, stop, serving) = start(router).await;
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        let _ = stop.send(());
        serving.await.unwrap().unwrap();
        answer
    }

    #[tokio::test]
    async fn header_names_are_written_as_older_tvs_read_them() {
        let router = Router::new().route(
            "/part",
            axum::routing::get(|| async {
                let names = [("accept-ranges", "bytes"), ("content-range", "bytes 0-4/11")];
                (StatusCode::PARTIAL_CONTENT, names, "hello")
            }),
        );
        let answer = answer(router, "GET /part HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await;
        assert!(answer.starts_with("HTTP/1.1 206"), "{answer}");
        for line in ["Accept-Ranges: bytes", "Content-Range: bytes 0-4/11", "Content-Length: 5"] {
            assert!(answer.contains(&format!("\r\n{line}\r\n")), "no {line:?} in {answer}");
        }
    }

    #[tokio::test]
    async fn requests_know_the_address_they_came_from() {
        let router = Router::new().route(
            "/peer",
            axum::routing::get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.ip().to_string() }),
        );
        let answer = answer(router, "GET /peer HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await;
        assert!(answer.ends_with("\r\n\r\n127.0.0.1"), "{answer}");
    }

    /// What a request still waits for goes with its client: compress.rs
    /// counts on it, so an answer nobody reads is never compressed.
    #[tokio::test]
    async fn a_request_ends_when_its_client_goes_away() {
        let (began, ended) = (CancellationToken::new(), CancellationToken::new());
        let (begins, ends) = (began.clone(), ended.clone());
        let slow = || async move {
            let _ends = ends.drop_guard();
            begins.cancel();
            std::future::pending::<()>().await;
        };
        let (addr, stop, serving) = start(Router::new().route("/slow", axum::routing::get(slow))).await;
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n").await.unwrap();
        began.cancelled().await;
        assert!(!ended.is_cancelled());
        drop(stream);
        assert!(tokio::time::timeout(Duration::from_secs(10), ended.cancelled()).await.is_ok(), "it still runs");
        let _ = stop.send(());
        serving.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_client_that_never_finishes_its_request_is_let_go() {
        let timeout = Duration::from_millis(300);
        let router = Router::new().route("/who", axum::routing::get(|| async { "you" }));
        let (addr, stop, serving) = start_with(router, timeout, CAPS).await;
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(b"GET /who HTTP/1.1\r\n").await.unwrap();
        let mut answer = Vec::new();
        let read = tokio::time::timeout(timeout * 10, stream.read_to_end(&mut answer)).await;
        assert!(read.is_ok(), "still open after {:?}", timeout * 10);
        assert!(!String::from_utf8_lossy(&answer).contains("200 OK"));
        let _ = stop.send(());
        serving.await.unwrap().unwrap();
    }

    #[test]
    fn connections_are_capped_from_each_network_on_the_internet_and_in_all() {
        let open = Open::new(Caps { from_a_network: 2, from_outside: 4, in_all: 10 });
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        let outside = |text: &str| open.admit(Peer::Outside, ip(text));
        for nearby in ["127.0.0.1", "192.168.1.20", "10.1.2.3", "100.101.102.103", "fd7a:115c:a1e0::1", "::1"] {
            assert_eq!(Peer::by_address(ip(nearby)), Peer::Home, "{nearby}");
        }
        assert_eq!(Peer::by_address(ip("203.0.113.7")), Peer::Outside);
        let first = outside("203.0.113.7").unwrap();
        let _second = outside("::ffff:203.0.113.7").unwrap();
        assert!(outside("203.0.113.7").is_none(), "a third from the network is closed");
        let other = outside("2001:db8:1:2::9").unwrap();
        let _same = outside("2001:db8:1:2:ffff::1").unwrap();
        drop(first);
        assert!(outside("2001:db8:1:2::1").is_none(), "a /64 is one network, and it has two");
        let _proxied = open.admit(Peer::NamedProxy, ip("203.0.113.7")).unwrap();
        assert!(outside("2001:db8:1:3::9").is_none(), "four from the internet in all");
        let home: Vec<_> = (0..6).map(|_| open.admit(Peer::Home, ip("192.168.1.20")).unwrap()).collect();
        assert!(open.admit(Peer::Home, ip("192.168.1.20")).is_none(), "ten in all, the home's too");
        drop(home);
        drop(other);
        assert!(outside("2001:db8:1:3::9").is_some(), "the home's connections never count from the internet");
    }

    #[tokio::test]
    async fn a_connection_past_the_cap_is_closed_and_the_next_taken_once_one_ends() {
        let router = Router::new().route("/who", axum::routing::get(|| async { "you" }));
        let (addr, stop, serving) =
            start_with(router, HEADER_TIMEOUT, Caps { from_a_network: 1, from_outside: 1, in_all: 1 }).await;
        let mut first = tokio::net::TcpStream::connect(addr).await.unwrap();
        // Known to be taken once it's answered.
        first.write_all(b"GET /who HTTP/1.1\r\nhost: x\r\n\r\n").await.unwrap();
        let mut buf = [0; 256];
        assert!(first.read(&mut buf).await.unwrap() > 0);
        let mut second = tokio::net::TcpStream::connect(addr).await.unwrap();
        let _ = second.write_all(b"GET /who HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await;
        let mut answer = Vec::new();
        let _ = second.read_to_end(&mut answer).await;
        assert!(answer.is_empty(), "closed unanswered: {}", String::from_utf8_lossy(&answer));
        drop(first);
        // The first's end is counted as its task ends: soon.
        let mut taken = false;
        for _ in 0..100 {
            let mut third = tokio::net::TcpStream::connect(addr).await.unwrap();
            let _ = third.write_all(b"GET /who HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await;
            let mut answer = String::new();
            let _ = third.read_to_string(&mut answer).await;
            if answer.ends_with("you") {
                taken = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(taken, "taken again once the first ended");
        let _ = stop.send(());
        serving.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_stop_lets_the_request_in_progress_finish() {
        let started = std::sync::Arc::new(tokio::sync::Notify::new());
        let (finish, finishing) = tokio::sync::watch::channel(false);
        let told = started.clone();
        let router = Router::new().route(
            "/slow",
            axum::routing::get(move || {
                told.notify_one();
                let mut finishing = finishing.clone();
                async move {
                    let _ = finishing.wait_for(|&done| done).await;
                    "done"
                }
            }),
        );
        let (addr, stop, serving) = start(router).await;
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n").await.unwrap();
        started.notified().await;
        let _ = stop.send(());
        tokio::task::yield_now().await;
        assert!(!serving.is_finished(), "it waits for the request");
        let _ = finish.send(true);
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        assert!(answer.ends_with("done"), "{answer}");
        serving.await.unwrap().unwrap();
        assert!(tokio::net::TcpStream::connect(addr).await.is_err(), "no more connections are taken");
    }
}
