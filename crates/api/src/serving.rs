//! Serving a router over HTTP/1, as `axum::serve` does, but with header
//! names written title-cased (`Content-Length`, not `content-length`):
//! older Samsung TVs read a file's size only from `Content-Length` or
//! `Content-Range` written with capitals, and refuse every seek in a file
//! whose size they don't know (specs/ops.md#ports).
//! `axum::serve` doesn't let its connections be set up that way.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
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

/// Serves `router` on `listener` until `until`; then stops taking
/// connections, lets the requests in progress finish, and returns once
/// every connection is closed. Each request carries the address it came
/// from as `ConnectInfo<SocketAddr>`, and the one it arrived at as
/// [`LocalAddress`].
pub async fn serve(
    listener: TcpListener,
    router: Router,
    until: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    serve_with(listener, router, until, HEADER_TIMEOUT).await
}

async fn serve_with(
    listener: TcpListener,
    router: Router,
    until: impl Future<Output = ()> + Send + 'static,
    header_timeout: Duration,
) -> io::Result<()> {
    // Canceled on the stop: each connection then finishes what it has.
    let stop = CancellationToken::new();
    let connections = TaskTracker::new();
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
        let router = router.clone();
        let stop = stop.clone();
        let local = stream.local_addr().ok().map(LocalAddress);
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
        start_with(router, HEADER_TIMEOUT).await
    }

    async fn start_with(
        router: Router,
        header_timeout: Duration,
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

    #[tokio::test]
    async fn a_client_that_never_finishes_its_request_is_let_go() {
        let timeout = Duration::from_millis(300);
        let router = Router::new().route("/who", axum::routing::get(|| async { "you" }));
        let (addr, stop, serving) = start_with(router, timeout).await;
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(b"GET /who HTTP/1.1\r\n").await.unwrap();
        let mut answer = Vec::new();
        let read = tokio::time::timeout(timeout * 10, stream.read_to_end(&mut answer)).await;
        assert!(read.is_ok(), "still open after {:?}", timeout * 10);
        assert!(!String::from_utf8_lossy(&answer).contains("200 OK"));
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
