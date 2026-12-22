#![allow(clippy::unwrap_used)]

use super::*;
use integrations::{Registry, SecretKey};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use serde_json::json;
use std::sync::LazyLock;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;

static CERT: LazyLock<rcgen::CertifiedKey<rcgen::KeyPair>> =
    LazyLock::new(|| rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap());
pub(super) fn root() -> lettre::transport::smtp::client::Certificate {
    lettre::transport::smtp::client::Certificate::from_der(CERT.cert.der().to_vec()).unwrap()
}

#[derive(Clone, Copy, PartialEq)]
enum Reply {
    Test,
    Accept,
    Notice,
    Verify,
    Invite,
    Refuse,
    Drop,
    BadLogin,
}

async fn listener(starttls: bool, replies: Vec<Reply>) -> (Value, tokio::task::JoinHandle<()>) {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CERT.cert.der().clone()],
            PrivatePkcs8KeyDer::from(CERT.signing_key.serialize_der()).into(),
        )
        .unwrap();
    let tls = TlsAcceptor::from(Arc::new(config));
    let task = tokio::spawn(async move {
        for reply in replies {
            let (stream, _) = socket.accept().await.unwrap();
            let mut io = BufReader::new(stream);
            let mut line = String::new();
            if starttls {
                io.write_all(b"220 local\r\n").await.unwrap();
                io.read_line(&mut line).await.unwrap();
                assert!(line.starts_with("EHLO "));
                io.write_all(b"250-local\r\n250 STARTTLS\r\n").await.unwrap();
                line.clear();
                io.read_line(&mut line).await.unwrap();
                assert_eq!(line, "STARTTLS\r\n");
                io.write_all(b"220 ready\r\n").await.unwrap();
            }
            let mut io = BufReader::new(tls.accept(io.into_inner()).await.unwrap());
            if !starttls {
                io.write_all(b"220 local\r\n").await.unwrap()
            }
            let mut data = false;
            let mut message = String::new();
            loop {
                line.clear();
                assert_ne!(io.read_line(&mut line).await.unwrap(), 0);
                let response = if data {
                    if line != ".\r\n" {
                        message.push_str(&line);
                        continue;
                    }
                    // Quoted-printable can wrap inside a name or link.
                    let message = message.replace("=\r\n", "");
                    if matches!(reply, Reply::Verify | Reply::Invite) {
                        if reply == Reply::Verify {
                            assert!(message.contains("Subject: Verify your email"));
                        } else {
                            assert!(message.contains("Accept invitation"));
                            assert!(message.contains("home network"));
                            assert!(message.contains("&lt;Alex&gt;"));
                        }
                        assert!(message.contains("text/plain") && message.contains("text/html"));
                        assert!(!message.split("text/html").last().unwrap().contains("<test>"));
                        assert!(message.contains("&lt;test&gt;"));
                        assert!(message.matches("https://bosh.example.com/").count() >= 2);
                    } else if reply == Reply::Notice {
                        assert!(message.contains("Subject: Backup failed"));
                        assert!(message.contains("Check the backup settings."));
                    } else {
                        assert!(message.contains("Subject: Bosh mail delivery"));
                    }
                    assert!(message.contains("To: watcher@example.com"));
                    assert!(message.contains("From: library@example.com"));
                    if reply == Reply::Drop {
                        break;
                    }
                    if reply == Reply::Refuse { "550 private provider details\r\n" } else { "250 accepted\r\n" }
                } else if line.starts_with("EHLO ") {
                    "250-local\r\n250 AUTH PLAIN\r\n"
                } else if line.starts_with("AUTH PLAIN ") {
                    assert_eq!(line, "AUTH PLAIN AHVzZXIAcGFzcw==\r\n");
                    if reply == Reply::BadLogin { "535 private provider details\r\n" } else { "235 ok\r\n" }
                } else if line == "QUIT\r\n" {
                    "221 bye\r\n"
                } else if line == "NOOP\r\n" {
                    assert!(reply == Reply::Test);
                    "250 ok\r\n"
                } else if line.starts_with("MAIL FROM:") || line.starts_with("RCPT TO:") {
                    assert!(reply != Reply::Test);
                    "250 ok\r\n"
                } else {
                    assert_eq!(line, "DATA\r\n");
                    data = true;
                    "354 send\r\n"
                };
                io.write_all(response.as_bytes()).await.unwrap();
                if response.starts_with('5') || response.starts_with("250 accepted") || line.starts_with("QUIT") {
                    break;
                }
            }
        }
    });
    (
        json!({"host":"127.0.0.1","port":port,"from":"library@example.com","username":"user","password":"pass","encryption":if starttls{"STARTTLS"}else{"TLS"}}),
        task,
    )
}

async fn mail() -> (Mail, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(Smtp)).unwrap();
    let context = Context::system();
    let connections =
        Connections::new(context.clone(), db, registry, SecretKey::derive(&[1; 32]), dir.path().join("cache"));
    (Mail::new(context, connections), dir)
}

#[tokio::test]
async fn tests_authenticate_without_sending_and_only_a_working_replacement_takes_over() {
    let (mail, _dir) = mail().await;
    let actor = Uuid::nil();
    let (first, task) = listener(true, vec![Reply::Test, Reply::Test, Reply::Accept]).await;
    let saved = mail.configure(actor, None, Some(first)).await.unwrap();
    assert_eq!(saved.secrets_set, ["password", "username"]);
    assert_eq!(saved.config.len(), 4);
    let id = Some(saved.id);
    mail.configure(actor, id, None).await.unwrap();
    let (bad, refused) = listener(false, vec![Reply::BadLogin]).await;
    assert_eq!(mail.configure(actor, id, Some(bad)).await.unwrap_err(), Failure::SignIn);
    refused.await.unwrap();
    assert_eq!(mail.connections.store().get(saved.id).await.unwrap().unwrap().config, saved.config);
    mail.send(actor, "watcher@example.com", "en", Template::Diagnostic).await.unwrap();
    task.await.unwrap();
    let (other, task) = listener(false, vec![Reply::Test]).await;
    assert_eq!(mail.configure(actor, None, Some(other.clone())).await.unwrap_err(), Failure::AlreadyConnected);
    let (previous, old) = mail.server(saved.id).unwrap();
    let new = mail.configure(actor, id, Some(other)).await.unwrap();
    assert_eq!(old.test().await, Err(Failure::Unavailable));
    mail.connections.report_health(saved.id, &previous, health(Err(Failure::Connect)));
    assert_eq!(mail.connections.health().get(saved.id), Some(Health::Online));
    assert_eq!(saved.id, new.id);
    assert_ne!(saved.config, new.config);
    task.await.unwrap();
    let (_, live) = mail.server(saved.id).unwrap();
    let one = live.budget.acquire(Priority::Interactive).await;
    let two = live.budget.acquire(Priority::Interactive).await;
    let queued = mail.send(actor, "waiting@example.com", "en", Template::Diagnostic);
    tokio::pin!(queued);
    // Poll through the store lookup until the send has spent its slot.
    let key = mail.sends.lock().unwrap().recipients.hash_one("waiting@example.com");
    while !mail.sends.lock().unwrap().attempts.iter().any(|(_, _, to)| *to == Some(key)) {
        tokio::select! {
            result = &mut queued => panic!("send finished before a permit was available: {result:?}"),
            () = tokio::task::yield_now() => {}
        }
    }
    mail.disconnect(saved.id).await.unwrap();
    drop((one, two));
    assert_eq!(queued.await, Err(Failure::Unavailable));
    assert_eq!(mail.connections.health().get(saved.id), None);
    assert_eq!(mail.send(actor, "watcher@example.com", "en", Template::Diagnostic).await, Err(Failure::Unavailable));
}

#[tokio::test]
async fn refusals_and_lost_replies_count_toward_the_recipient_limit() {
    let (mail, _dir) = mail().await;
    let actor = Uuid::nil();
    let (settings, task) = listener(false, vec![Reply::Test, Reply::Refuse, Reply::Drop, Reply::Accept]).await;
    let id = mail.configure(actor, None, Some(settings)).await.unwrap().id;
    let send = || mail.send(actor, "watcher@example.com", "en", Template::Diagnostic);
    assert_eq!(send().await, Err(Failure::Refused));
    assert!(
        matches!(mail.connections.health().get(id),Some(Health::Offline{reason,..}) if reason==Failure::Refused.reason())
    );
    assert_eq!(send().await, Err(Failure::Connect));
    send().await.unwrap();
    assert_eq!(mail.connections.health().get(id), Some(Health::Online));
    assert_eq!(
        mail.send(Uuid::from_u128(2), "WATCHER@example.com", "en", Template::Diagnostic).await,
        Err(Failure::Limited)
    );
    task.await.unwrap();
}

#[test]
fn limits_expire_and_apply_across_accounts() {
    for (personal, total, send) in [(5, 12, false), (20, 60, true)] {
        let mut window = Window::default();
        let take = |window: &mut Window, i: u128, secs| {
            window.take(
                Duration::from_secs(secs),
                Uuid::from_u128(i / personal),
                send.then(|| format!("{i}@example.com")),
            )
        };
        for i in 0..total {
            take(&mut window, i, 0).unwrap();
            if i + 1 == personal {
                assert_eq!(take(&mut window, 0, 59), Err(Failure::Limited))
            }
        }
        assert_eq!(take(&mut window, 100, 59), Err(Failure::Limited));
        take(&mut window, 0, 60).unwrap();
    }
}

#[test]
fn addresses_are_single_mailboxes() {
    for text in [
        "a@example.com\r\nBcc: b@example.com",
        "a@example.com,b@example.com",
        "Name <a@example.com>",
        "a@b@c",
        "missing",
    ] {
        assert_eq!(mailbox(text), Err(Failure::Invalid));
    }
}

#[tokio::test]
async fn a_server_without_starttls_never_gets_credentials_or_a_saved_connection() {
    let (mail, _dir) = mail().await;
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (stream, _) = socket.accept().await.unwrap();
        let mut io = BufReader::new(stream);
        io.write_all(b"220 local\r\n").await.unwrap();
        let mut line = String::new();
        io.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("EHLO "));
        io.write_all(b"250-local\r\n250 AUTH PLAIN\r\n").await.unwrap();
        line.clear();
        io.read_line(&mut line).await.unwrap();
        assert!(line.is_empty() || line == "QUIT\r\n");
    });
    let settings = json!({"host":"127.0.0.1","port":port,"from":"library@example.com","username":"user","password":"pass","encryption":"STARTTLS"});
    assert!(mail.configure(Uuid::nil(), None, Some(settings)).await.is_err());
    server.await.unwrap();
    assert!(mail.saved().await.unwrap().is_none());
}

#[tokio::test]
async fn verification_and_invitations_send_both_parts_and_escape_names() {
    let (mail, _dir) = mail().await;
    let (settings, task) = listener(false, vec![Reply::Test, Reply::Verify, Reply::Invite]).await;
    let actor = Uuid::nil();
    mail.configure(actor, None, Some(settings)).await.unwrap();
    mail.send(
        actor,
        "watcher@example.com",
        "en",
        Template::Verification { name: "<test>".into(), link: "https://bosh.example.com/verify#token".into() },
    )
    .await
    .unwrap();
    mail.send(
        actor,
        "watcher@example.com",
        "en",
        Template::Invitation {
            name: "<test>".into(),
            inviter: "<Alex>".into(),
            link: "https://bosh.example.com/invite/code#email=token".into(),
            expires: "2026-12-22".into(),
            access: Access::Home,
        },
    )
    .await
    .unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn notifier_checks_the_connection_after_rechecking_the_recipient() {
    let (mail, _dir) = mail().await;
    let actor = Uuid::from_u128(1);
    let (settings, task) = listener(false, vec![Reply::Test, Reply::Notice]).await;
    let id = mail.configure(actor, None, Some(settings)).await.unwrap().id;
    let notice = || Template::Notice { title: "Backup failed".into(), body: "Check the backup settings.".into() };
    mail.send(actor, "watcher@example.com", "en", notice()).await.unwrap();
    task.await.unwrap();
    let result = mail
        .send_if(actor, "watcher@example.com", "en", notice(), async {
            mail.disconnect(id).await.unwrap();
            true
        })
        .await;
    assert_eq!(result, Err(Failure::Unavailable));
}
