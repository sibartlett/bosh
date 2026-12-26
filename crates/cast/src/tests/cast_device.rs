// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/tests/cast_devices.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: its fake Cast device and setup API, on rustls with
// ring, answering Bosh's sender.
//! A Google Cast device on this computer, speaking Cast over TLS with a
//! certificate of its own making, as real ones have; and a setup API.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio_rustls::rustls;

use crate::googlecast::frame::{self, Message};

/// What the fake device was sent: (destination, payload), and a GONE to no
/// one as each connection ends.
pub type Sent = mpsc::UnboundedReceiver<(String, Value)>;
/// What the test makes it say, as Google's player: a MEDIA_STATUS.
pub type Say = mpsc::UnboundedSender<Value>;

/// How the fake device behaves, as the test sets it.
pub struct Knobs {
    /// How many loads it refuses next, as a device does a stream it can't
    /// decode.
    pub refuse: AtomicUsize,
    /// It hangs up on a launch, once it has refused the loads it was to.
    pub hangs_up: AtomicBool,
    /// It never answers a load, as a device stuck starting.
    pub silent: AtomicBool,
    /// Whether Google's player runs on it.
    pub running: AtomicBool,
    /// Whether a stream is loaded in the player.
    pub loaded: AtomicBool,
    /// A load ends what the player plays, whether or not it's then taken, as
    /// on most devices: every other connection is told.
    pub drops: AtomicBool,
    /// A load it never answered is still under way.
    pub loading: AtomicBool,
    /// Tells every connection but the one named that its media ended.
    interrupted: tokio::sync::broadcast::Sender<usize>,
    /// While set, it opens the player it's asked for: the launch is answered,
    /// and every connection told, once it's cleared.
    pub opening: watch::Sender<bool>,
}

impl Default for Knobs {
    fn default() -> Self {
        Self {
            refuse: AtomicUsize::new(0),
            hangs_up: AtomicBool::new(false),
            silent: AtomicBool::new(false),
            running: AtomicBool::new(true),
            loaded: AtomicBool::new(false),
            drops: AtomicBool::new(false),
            loading: AtomicBool::new(false),
            interrupted: tokio::sync::broadcast::Sender::new(16),
            opening: watch::Sender::new(false),
        }
    }
}

pub async fn fake_device() -> (SocketAddr, Sent, Say, Arc<Knobs>) {
    let made = rcgen::generate_simple_self_signed(vec!["cast".to_owned()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sent_tx, sent) = mpsc::unbounded_channel();
    let (say, said) = mpsc::unbounded_channel::<Value>();
    let said = Arc::new(tokio::sync::Mutex::new(said));
    let knobs = Arc::new(Knobs::default());
    let fake = knobs.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, sent_tx, said, fake) = (acceptor.clone(), sent_tx.clone(), said.clone(), fake.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(tcp).await {
                    serve(stream, sent_tx.clone(), said, fake).await;
                    let _ = sent_tx.send((String::new(), json!({"type": "GONE"})));
                }
            });
        }
    });
    (address, sent, say, knobs)
}

/// A Cast device's setup API on this computer, answering `answer` to
/// whatever it is asked.
pub async fn setup_api(answer: Value) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let body = answer.to_string();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut request = [0; 4096];
                let _ = tcp.read(&mut request).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = tcp.write_all(head.as_bytes()).await;
                let _ = tcp.write_all(body.as_bytes()).await;
            });
        }
    });
    address
}

async fn serve(
    stream: tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
    sent_tx: mpsc::UnboundedSender<(String, Value)>,
    said: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>,
    fake: Arc<Knobs>,
) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let reply = |source: &str, namespace: &str, payload: Value| Message {
        source: source.into(),
        destination: "sender-bosh".into(),
        namespace: format!("urn:x-cast:com.google.cast.{namespace}"),
        payload: payload.to_string(),
    };
    let mut at = 0.0;
    let receiver = |id: &Value| {
        let apps = match fake.running.load(Ordering::SeqCst) {
            true => json!([{"appId": "CC1AD845", "transportId": "web-5", "sessionId": "s-1"}]),
            false => json!([]),
        };
        json!({"type": "RECEIVER_STATUS", "requestId": id, "status": {
            "applications": apps,
            "volume": {"level": 0.5, "muted": false},
        }})
    };
    let mut opening = fake.opening.subscribe();
    let mut interrupted = fake.interrupted.subscribe();
    static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
    let connection = CONNECTIONS.fetch_add(1, Ordering::SeqCst);
    // The launch it answers once the player has opened.
    let mut launch = json!(0);
    loop {
        let message = tokio::select! {
            read = frame::read(&mut reader) => match read {
                Ok(Some(message)) => message,
                _ => return,
            },
            Some(status) = async { said.lock().await.recv().await } => {
                // Where it says it is, it stays.
                at = status["status"][0]["currentTime"].as_f64().unwrap_or(at);
                if frame::write(&mut writer, &reply("web-5", "media", status)).await.is_err() {
                    return;
                }
                continue;
            }
            Ok(by) = interrupted.recv() => {
                let ended = json!({"type": "MEDIA_STATUS", "requestId": 0, "status": [
                    {"mediaSessionId": 7, "playerState": "IDLE", "idleReason": "INTERRUPTED"}
                ]});
                if by != connection && frame::write(&mut writer, &reply("web-5", "media", ended)).await.is_err() {
                    return;
                }
                continue;
            }
            Ok(()) = opening.changed() => {
                if !*opening.borrow_and_update() {
                    fake.running.store(true, Ordering::SeqCst);
                    let opened = receiver(&std::mem::replace(&mut launch, json!(0)));
                    if frame::write(&mut writer, &reply("receiver-0", "receiver", opened)).await.is_err() {
                        return;
                    }
                }
                continue;
            }
        };
        if message.namespace.ends_with("heartbeat") {
            continue;
        }
        let payload: Value = serde_json::from_str(&message.payload).unwrap();
        let _ = sent_tx.send((message.destination.clone(), payload.clone()));
        let id = payload["requestId"].clone();
        if payload["type"] == "LOAD" && fake.drops.load(Ordering::SeqCst) {
            fake.loaded.store(false, Ordering::SeqCst);
            let _ = fake.interrupted.send(connection);
        }
        let answer = match payload["type"].as_str() {
            Some("LAUNCH")
                if fake.hangs_up.load(Ordering::SeqCst) && fake.refuse.load(Ordering::SeqCst) == 0 =>
            {
                return;
            }
            Some("LAUNCH") if *fake.opening.borrow() => {
                launch = id;
                None
            }
            Some("LAUNCH") => Some(reply("receiver-0", "receiver", receiver(&id))),
            Some("GET_STATUS") if message.destination == "receiver-0" => {
                Some(reply("receiver-0", "receiver", receiver(&id)))
            }
            Some("LOAD") if fake.silent.load(Ordering::SeqCst) => {
                fake.loading.store(true, Ordering::SeqCst);
                None
            }
            Some("LOAD")
                if fake.refuse.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() =>
            {
                Some(reply("web-5", "media", json!({"type": "LOAD_FAILED", "requestId": id})))
            }
            Some("LOAD") => {
                at = payload["currentTime"].as_f64().unwrap_or(0.0);
                fake.loaded.store(true, Ordering::SeqCst);
                Some(reply("web-5", "media", status(&id, "PLAYING", at)))
            }
            Some("GET_STATUS") if message.destination == "web-5" && !fake.loaded.load(Ordering::SeqCst) => {
                let status = match fake.loading.load(Ordering::SeqCst) {
                    true => {
                        json!([{"mediaSessionId": 8, "playerState": "IDLE", "extendedStatus": {"playerState": "LOADING"}}])
                    }
                    false => json!([]),
                };
                Some(reply("web-5", "media", json!({"type": "MEDIA_STATUS", "requestId": id, "status": status})))
            }
            Some("GET_STATUS") if message.destination == "web-5" => {
                Some(reply("web-5", "media", status(&id, "PLAYING", at)))
            }
            Some("PAUSE") => Some(reply("web-5", "media", status(&id, "PAUSED", at))),
            _ => None,
        };
        if let Some(answer) = answer
            && frame::write(&mut writer, &answer).await.is_err()
        {
            return;
        }
    }
}

pub fn status(id: &Value, state: &str, at: f64) -> Value {
    json!({"type": "MEDIA_STATUS", "requestId": id, "status": [
        {"mediaSessionId": 7, "playerState": state, "currentTime": at}
    ]})
}

/// The next message of `kind` the device was sent, others skipped.
pub async fn next(sent: &mut Sent, kind: &str) -> (String, Value) {
    let wait = async {
        loop {
            let (to, payload) = sent.recv().await.expect("the connection is open");
            if payload["type"] == kind {
                return (to, payload);
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(15), wait).await.unwrap_or_else(|_| panic!("no {kind}"))
}

/// The next STOP that closes the device's player, not one of a stream alone.
pub async fn closed(sent: &mut Sent) {
    while next(sent, "STOP").await.0 != "receiver-0" {}
}

/// The server asks what the player it launched plays, and leaves it be.
pub async fn left_open(sent: &mut Sent) {
    while next(sent, "GET_STATUS").await.0 != "web-5" {}
    loop {
        let (to, payload) = sent.recv().await.unwrap();
        assert!(payload["type"] != "STOP", "{to} was stopped");
        if payload["type"] == "GONE" {
            return;
        }
    }
}

/// The device was sent no STOP that closes its player since what was read of
/// it: a stream's alone, at most.
pub fn never_closed(sent: &mut Sent) {
    while let Ok((to, payload)) = sent.try_recv() {
        assert!(payload["type"] != "STOP" || to != "receiver-0", "its player was closed");
    }
}
