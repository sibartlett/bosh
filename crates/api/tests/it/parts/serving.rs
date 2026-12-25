use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use api::testing::serving::{CAPS, Caps, HEADER_TIMEOUT, Open, Peer, serve_with};
use axum::Router;
use axum::extract::ConnectInfo;
use axum::http::StatusCode;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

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
