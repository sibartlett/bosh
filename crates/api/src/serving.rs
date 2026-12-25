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
pub const HEADER_TIMEOUT: Duration = Duration::from_secs(30);

/// The connections open at once a listener takes.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    pub from_a_network: usize,
    pub from_outside: usize,
    pub in_all: usize,
}

/// From one network on the internet, far more than a household away from
/// home sharing an address uses (each browser keeps six or so, and each
/// stream, event stream and socket one), far fewer than would starve
/// everyone else; from the internet in all, leaving the home room; and in
/// all, from anywhere, so a flood through a proxy nearby that isn't named
/// can't use up the server's file handles either.
pub const CAPS: Caps = Caps { from_a_network: 256, from_outside: 4096, in_all: 16_384 };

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

pub async fn serve_with(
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
pub struct Open(Arc<(Caps, Mutex<Counts>)>);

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
    pub fn new(caps: Caps) -> Self {
        Self(Arc::new((caps, Mutex::default())))
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.0.1.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a connection from `ip`, which is where `peer` says, until
    /// what's given is dropped; none past a cap. An outside peer counts by
    /// its network: an IPv4 address, or an IPv6 address's /64 (one home's,
    /// which it may rotate through).
    pub fn admit(&self, peer: Peer, ip: IpAddr) -> Option<Admitted> {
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
pub struct Admitted {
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
