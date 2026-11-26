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
use tokio::sync::mpsc;
use tokio_rustls::rustls;

use crate::googlecast::frame::{self, Message};

/// What the fake device was sent: (destination, payload).
pub type Sent = mpsc::UnboundedReceiver<(String, Value)>;
/// What the test makes it say, as Google's player: a MEDIA_STATUS.
pub type Say = mpsc::UnboundedSender<Value>;

/// How the fake device behaves, as the test sets it.
#[derive(Default)]
pub struct Knobs {
    /// How many loads it refuses next, as a device does a stream it can't
    /// decode.
    pub refuse: AtomicUsize,
    /// It never answers a load, as a device stuck starting.
    pub silent: AtomicBool,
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
                    serve(stream, sent_tx, said, fake).await;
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
        json!({"type": "RECEIVER_STATUS", "requestId": id, "status": {
            "applications": [{"appId": "CC1AD845", "transportId": "web-5", "sessionId": "s-1"}],
            "volume": {"level": 0.5, "muted": false},
        }})
    };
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
        };
        if message.namespace.ends_with("heartbeat") {
            continue;
        }
        let payload: Value = serde_json::from_str(&message.payload).unwrap();
        let _ = sent_tx.send((message.destination.clone(), payload.clone()));
        let id = payload["requestId"].clone();
        let answer = match payload["type"].as_str() {
            Some("LAUNCH") => Some(reply("receiver-0", "receiver", receiver(&id))),
            Some("GET_STATUS") if message.destination == "receiver-0" => {
                Some(reply("receiver-0", "receiver", receiver(&id)))
            }
            Some("LOAD") if fake.silent.load(Ordering::SeqCst) => None,
            Some("LOAD")
                if fake.refuse.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() =>
            {
                Some(reply("web-5", "media", json!({"type": "LOAD_FAILED", "requestId": id})))
            }
            Some("LOAD") => {
                at = payload["currentTime"].as_f64().unwrap_or(0.0);
                Some(reply("web-5", "media", status(&id, "PLAYING", at)))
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
