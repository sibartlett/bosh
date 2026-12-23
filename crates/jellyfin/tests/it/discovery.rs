//! Jellyfin apps looking for servers on the local network
//! (jellyfin.md#discovery), over real UDP sockets on ports the system
//! picks: the answer, who and what is answered, the limits, the off switch
//! and a port another program has.

#![allow(clippy::unwrap_used)]

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use context::{Context, ManualClock, SeededRandom};
use jellyfin::Listening;
use jellyfin::discovery::Options;
use tokio::net::UdpSocket;
use tokio::sync::watch;

const QUESTION: &[u8] = b"who is JellyfinServer?";
/// Where the server's HTTP is said to listen.
const HTTP: &str = "127.0.0.1:2674";

struct Server {
    _dir: tempfile::TempDir,
    jellyfin: jellyfin::Jellyfin,
    accounts: accounts::Accounts,
    clock: Arc<ManualClock>,
    db: db::Db,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let registry = integrations::Registry::new();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let kept = db.clone();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections,
        playback::Transcoders::new(),
    );
    let seer = limits::Seer::new(limits::ProfileLimits::new(context.clone(), db), Arc::new(accounts.clone()));
    let jellyfin = jellyfin::Jellyfin::new(
        context,
        accounts.clone(),
        catalog,
        playback,
        None,
        seer,
        &[5; 32],
        i18n::ServerLanguage::new(),
    );
    Server { _dir: dir, jellyfin, accounts, clock, db: kept }
}

fn options(port: u16) -> Options {
    Options { port, ..Options::new(HTTP.parse().unwrap()) }
}

/// Waits (5 s at most) until `listening` says what `wanted` accepts.
async fn until(listening: &mut watch::Receiver<Listening>, wanted: impl Fn(&Listening) -> bool) -> Listening {
    *tokio::time::timeout(Duration::from_secs(5), listening.wait_for(wanted)).await.unwrap().unwrap()
}

/// Waits until discovery answers, and gives where.
async fn answering(listening: &mut watch::Receiver<Listening>) -> SocketAddr {
    match until(listening, |l| matches!(l, Listening::On(_))).await {
        Listening::On(at) => at,
        other => panic!("{other:?}"),
    }
}

/// An app on this computer.
async fn new_app() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").await.unwrap()
}

/// The answer to `question` sent to `at`, if one comes within `wait`.
/// Windows says a question sent where nothing listens (discovery turned
/// off) as a "connection reset" of the next receive: no answer, waited past.
async fn ask(app: &UdpSocket, at: SocketAddr, question: &[u8], wait: Duration) -> Option<String> {
    app.send_to(question, at).await.unwrap();
    let mut answer = [0u8; 1024];
    let received = tokio::time::timeout(wait, async {
        loop {
            match app.recv_from(&mut answer).await {
                Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => return other,
            }
        }
    });
    let (length, from) = received.await.ok()?.unwrap();
    assert_eq!(from, at, "answered from the port asked");
    Some(String::from_utf8(answer[..length].to_vec()).unwrap())
}

const ANSWERED: Duration = Duration::from_secs(5);
/// How long an answer that shouldn't come is waited for.
const NOT_ANSWERED: Duration = Duration::from_millis(300);

#[tokio::test]
async fn the_answer_is_jellyfins() {
    let s = server().await;
    let discovery = s.jellyfin.discovery(options(0));
    let at = answering(&mut discovery.listening()).await;
    assert_eq!(at.ip(), "127.0.0.1".parse::<IpAddr>().unwrap(), "on loopback alone, as HTTP is");
    let app = new_app().await;
    let answer = ask(&app, at, QUESTION, ANSWERED).await.unwrap();
    let id: String = {
        let value: serde_json::Value = serde_json::from_str(&answer).unwrap();
        value["Id"].as_str().unwrap().to_owned()
    };
    assert_eq!(id.len(), 32, "Jellyfin's ids: 32 hexadecimal digits");
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        answer,
        format!(r#"{{"Address":"http://{HTTP}","Id":"{id}","Name":"Bosh","EndpointAddress":null}}"#),
        "Jellyfin's names, in its order"
    );

    // The server's name once it has one, and the same id as
    // /System/Info/Public.
    s.accounts.set_server_name("Den").await.unwrap();
    s.clock.advance(Duration::from_secs(1));
    let answer = ask(&app, at, b"WHO IS JELLYFINSERVER?", ANSWERED).await.unwrap();
    assert!(answer.contains(r#""Name":"Den""#), "{answer}");
    let info = s.jellyfin.router();
    let response = tower::ServiceExt::oneshot(
        info,
        axum::http::Request::get("/System/Info/Public").body(axum::body::Body::empty()).unwrap(),
    )
    .await
    .unwrap();
    let body = http_body_util::BodyExt::collect(response.into_body()).await.unwrap().to_bytes();
    let info: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(info["Id"], id.as_str());
    assert_eq!(info["ServerName"], "Den");

    s.jellyfin.stop();
    discovery.stopped(Duration::from_secs(5)).await;
}

#[tokio::test]
async fn only_the_question_is_answered() {
    let s = server().await;
    let discovery = s.jellyfin.discovery(options(0));
    let at = answering(&mut discovery.listening()).await;
    let app = new_app().await;
    for other in [&b"who is EmbyServer?"[..], b"who is JellyfinServer", b"", b"{\"Address\":\"x\"}", &[0xff; 400]] {
        assert_eq!(ask(&app, at, other, NOT_ANSWERED).await, None, "{other:?}");
    }
    // A question with more around it is one, as Jellyfin reads it.
    assert!(ask(&app, at, b"hello, who is jellyfinserver? thanks", ANSWERED).await.is_some());
    // A datagram longer than any question isn't the end of listening.
    let _ = ask(&app, at, &[b'x'; 4000], NOT_ANSWERED).await;
    s.clock.advance(Duration::from_secs(5));
    assert!(ask(&app, at, QUESTION, ANSWERED).await.is_some());
}

/// An app that asks and closes its socket before the answer comes: on
/// Windows, the "port unreachable" that comes back is an error of the
/// listener's next receive, which mustn't stop it answering the next app.
#[tokio::test]
async fn an_app_gone_before_its_answer_doesnt_stop_listening() {
    let s = server().await;
    let discovery = s.jellyfin.discovery(options(0));
    let at = answering(&mut discovery.listening()).await;
    let gone = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    gone.send_to(QUESTION, at).unwrap();
    drop(gone);
    // The answer reaches its closed port, and the reset comes back.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let app = new_app().await;
    assert!(ask(&app, at, QUESTION, ANSWERED).await.is_some());
    assert_eq!(*discovery.listening().borrow(), Listening::On(at));
}

#[tokio::test]
async fn senders_off_the_local_network_are_not_answered() {
    let s = server().await;
    // Loopback counted as off the local network, as a public address is.
    let not_loopback: fn(IpAddr) -> bool = |ip| !ip.is_loopback();
    let discovery = s.jellyfin.discovery(Options { local: not_loopback, ..options(0) });
    let at = answering(&mut discovery.listening()).await;
    assert_eq!(ask(&new_app().await, at, QUESTION, NOT_ANSWERED).await, None);
}

#[tokio::test]
async fn answers_are_limited() {
    let s = server().await;
    let discovery = s.jellyfin.discovery(options(0));
    let at = answering(&mut discovery.listening()).await;
    let app = new_app().await;
    // The clock doesn't move: three answers, then none.
    let mut answered = 0;
    for _ in 0..6 {
        if ask(&app, at, QUESTION, if answered < 3 { ANSWERED } else { NOT_ANSWERED }).await.is_some() {
            answered += 1;
        }
    }
    assert_eq!(answered, 3, "an address's three at once");
    // Another port on the same address shares its allowance.
    let other = new_app().await;
    assert_eq!(ask(&other, at, QUESTION, NOT_ANSWERED).await, None);
    // One a second after.
    s.clock.advance(Duration::from_secs(1));
    assert!(ask(&app, at, QUESTION, ANSWERED).await.is_some());
    assert_eq!(ask(&app, at, QUESTION, NOT_ANSWERED).await, None);
}

#[tokio::test]
async fn turned_off_it_answers_nothing_and_lets_the_port_go() {
    let s = server().await;
    let discovery = s.jellyfin.discovery(options(0));
    let mut listening = discovery.listening();
    let at = answering(&mut listening).await;
    let app = new_app().await;
    assert!(ask(&app, at, QUESTION, ANSWERED).await.is_some());

    s.accounts.set_discovery(false).await.unwrap();
    assert!(!s.accounts.discovery_on().await.unwrap());
    until(&mut listening, |l| *l == Listening::Off).await;
    assert_eq!(ask(&app, at, QUESTION, NOT_ANSWERED).await, None);
    let freed = std::net::UdpSocket::bind(at).unwrap();
    drop(freed);

    s.accounts.set_discovery(true).await.unwrap();
    let again = answering(&mut listening).await;
    assert!(ask(&app, again, QUESTION, ANSWERED).await.is_some());
}

#[tokio::test]
async fn off_from_the_start_it_never_listens() {
    let s = server().await;
    s.accounts.set_discovery(false).await.unwrap();
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    drop(taken);
    let discovery = s.jellyfin.discovery(options(port));
    until(&mut discovery.listening(), |l| *l == Listening::Off).await;
    std::net::UdpSocket::bind(("127.0.0.1", port)).unwrap();
}

#[tokio::test]
async fn a_port_another_program_has_is_passed_over() {
    let s = server().await;
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let discovery = s.jellyfin.discovery(options(port));
    let mut listening = discovery.listening();
    until(&mut listening, |l| *l == Listening::PortTaken).await;
    // The program keeps it, undisturbed, and the server goes on.
    taken.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let app = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    app.send_to(QUESTION, ("127.0.0.1", port)).unwrap();
    let mut got = [0u8; 64];
    assert_eq!(taken.recv_from(&mut got).unwrap().0, QUESTION.len(), "the question reached its program");
    s.jellyfin.stop();
    discovery.stopped(Duration::from_secs(5)).await;
}

#[tokio::test]
async fn an_ipv6_address_alone_is_not_listened_for() {
    let s = server().await;
    let discovery = s.jellyfin.discovery(Options { port: 0, ..Options::new("[::1]:2674".parse().unwrap()) });
    until(&mut discovery.listening(), |l| *l == Listening::NotOnIpv4).await;
}

/// Runs `sql` on the server's database.
pub(crate) async fn run(db: &db::Db, sql: &'static str) {
    let mut tx = db.write().await.unwrap();
    sqlx::query(sql).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

/// A setting that couldn't be read is read again a few seconds on, however
/// many questions come meanwhile: they don't put the read off.
#[tokio::test]
async fn questions_dont_put_off_reading_the_setting_again() {
    let s = server().await;
    // The setting can't be read: discovery stays on, and reads it again soon.
    run(&s.db, "ALTER TABLE jellyfin_settings RENAME TO jellyfin_settings_aside").await;
    let discovery = s.jellyfin.discovery(Options { read_again_after: Duration::from_millis(250), ..options(0) });
    let mut listening = discovery.listening();
    let at = answering(&mut listening).await;
    // It can be read again, and says off, though nothing says it changed.
    run(&s.db, "ALTER TABLE jellyfin_settings_aside RENAME TO jellyfin_settings").await;
    run(
        &s.db,
        "INSERT INTO jellyfin_settings (id, discovery) VALUES (1, 0) ON CONFLICT (id) DO UPDATE SET discovery = 0",
    )
    .await;

    // Questions far more often than the read waits (a quarter of a second
    // here): it's read again all the same, the wait never begun again.
    let app = new_app().await;
    let mut asked = 0;
    while *listening.borrow() != Listening::Off {
        assert!(asked < 100, "never read again: {:?}", *listening.borrow());
        app.send_to(QUESTION, at).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        asked += 1;
    }
}
