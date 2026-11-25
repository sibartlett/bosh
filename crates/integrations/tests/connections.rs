//! Connections saved, opened and checked, with a fake integration.

#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use context::{Context, ManualClock, SeededRandom};
use integrations::{
    BoxFuture, Config, Connection, ConnectionContext, Connections, Fact, Health, Integration, OpenError, OpenFailed,
    Opened, Reason, Registry, Role, SecretKey, Secrets, StoreError, Summary,
};
use schemars::Schema;
use serde_json::json;
use uuid::Uuid;

/// What the fake integration was given when it last opened.
struct Seen {
    token: Mutex<Option<String>>,
    roles: Mutex<Vec<Role>>,
    closed: AtomicUsize,
    /// A region whose opens wait for a permit from `gate`.
    slow: Mutex<Option<String>>,
    gate: tokio::sync::Semaphore,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            token: Mutex::default(),
            roles: Mutex::default(),
            closed: AtomicUsize::default(),
            slow: Mutex::default(),
            gate: tokio::sync::Semaphore::new(0),
        }
    }
}

struct Fake {
    seen: Arc<Seen>,
    online: Arc<AtomicBool>,
}

struct FakeConnection {
    online: Arc<AtomicBool>,
    seen: Arc<Seen>,
}

impl Connection for FakeConnection {
    fn health(&self) -> BoxFuture<'_, Health> {
        let health = if self.online.load(Ordering::SeqCst) {
            Health::Online
        } else {
            Health::offline(Reason::new("unreachable"))
        };
        Box::pin(std::future::ready(health))
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.seen.closed.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(()))
    }
}

impl Integration for Fake {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::MetadataProvider, Role::Notifier]
    }

    fn config_schema(&self) -> Schema {
        Schema::try_from(json!({
            "type": "object",
            "properties": {
                "region": { "type": "string" },
                "token": { "type": "string", "writeOnly": true }
            },
            "required": ["region"],
            "additionalProperties": false
        }))
        .unwrap()
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let token = secrets.get("token").map(|t| t.expose().to_owned());
            cx.log.info(&format!("opening with {}", token.clone().unwrap_or_default()));
            *self.seen.token.lock().unwrap() = token;
            *self.seen.roles.lock().unwrap() = cx.roles.clone();
            let slow = self.seen.slow.lock().unwrap().clone();
            if slow.is_some_and(|slow| config.as_map()["region"] == slow.as_str()) {
                self.seen.gate.acquire().await.unwrap().forget();
            }
            if config.as_map()["region"] == "nowhere" {
                return Err(OpenError::new(Reason::new("no_such_region")));
            }
            Ok(Opened {
                connection: Arc::new(FakeConnection { online: self.online.clone(), seen: self.seen.clone() }),
                summary: Summary { facts: vec![Fact::new("found_items").with("count", "3")] },
            })
        })
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    db: db::Db,
    context: Context,
    seen: Arc<Seen>,
    online: Arc<AtomicBool>,
    connections: Connections,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(5)));
    let seen = Arc::new(Seen::default());
    let online = Arc::new(AtomicBool::new(true));
    let connections = connections_with(&db, &context, &dir, &seen, &online, [9; 32]);
    Setup { _dir: dir, db, context, seen, online, connections }
}

fn connections_with(
    db: &db::Db,
    context: &Context,
    dir: &tempfile::TempDir,
    seen: &Arc<Seen>,
    online: &Arc<AtomicBool>,
    secret_key: [u8; 32],
) -> Connections {
    let mut registry = Registry::new();
    registry.register(Arc::new(Fake { seen: seen.clone(), online: online.clone() })).unwrap();
    Connections::new(
        context.clone(),
        db.clone(),
        registry,
        SecretKey::derive(&secret_key),
        dir.path().join("cache/connections"),
    )
}

fn fake(s: &Setup) -> Arc<dyn Integration> {
    s.connections.registry().get("fake").unwrap().clone()
}

#[tokio::test]
async fn a_secret_is_stored_sealed_and_never_read_back() {
    let s = setup().await;
    let store = s.connections.store();
    let info = store
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu", "token": "hunter2" }))
        .await
        .unwrap();
    assert_eq!(info.secrets_set, ["token"]);
    assert_eq!(info.config, json!({ "region": "eu" }).as_object().unwrap().clone());

    let answers = [
        serde_json::to_string(&info).unwrap(),
        serde_json::to_string(&store.get(info.id).await.unwrap()).unwrap(),
        serde_json::to_string(&store.list().await.unwrap()).unwrap(),
        format!("{info:?}"),
    ];
    for answer in answers {
        assert!(!answer.contains("hunter2"), "{answer}");
        assert!(answer.contains("token"), "says it's set: {answer}");
    }

    // Not in the database as it is: in no table, in no column.
    let rows: Vec<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT nonce, sealed FROM connection_secrets").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(rows.len(), 1);
    let dump: Vec<String> =
        sqlx::query_scalar("SELECT name || roles || config FROM connections").fetch_all(s.db.read()).await.unwrap();
    assert!(rows.iter().all(|(_, sealed)| !sealed.windows(7).any(|w| w == b"hunter2")));
    assert!(dump.iter().all(|row| !row.contains("hunter2")), "{dump:?}");
}

#[tokio::test]
async fn editing_without_a_secret_keeps_it_and_null_removes_it() {
    let s = setup().await;
    let store = s.connections.store();
    let integration = fake(&s);
    let info = store
        .create(integration.as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu", "token": "hunter2" }))
        .await
        .unwrap();

    let edited = store
        .update(info.id, integration.as_ref(), "Renamed", &[Role::MetadataProvider], json!({ "region": "us" }))
        .await
        .unwrap();
    assert_eq!((edited.name.as_str(), edited.secrets_set.as_slice()), ("Renamed", ["token".to_owned()].as_slice()));
    s.connections.open(info.id).await.unwrap();
    assert_eq!(s.seen.token.lock().unwrap().as_deref(), Some("hunter2"), "the saved one");
    assert_eq!(*s.seen.roles.lock().unwrap(), [Role::MetadataProvider]);

    let replaced = store
        .update(info.id, integration.as_ref(), "Renamed", &[Role::Notifier], json!({ "region": "us", "token": "new" }))
        .await
        .unwrap();
    assert_eq!(replaced.secrets_set, ["token"]);
    s.connections.open(info.id).await.unwrap();
    assert_eq!(s.seen.token.lock().unwrap().as_deref(), Some("new"));

    let removed = store
        .update(info.id, integration.as_ref(), "Renamed", &[Role::Notifier], json!({ "region": "us", "token": null }))
        .await
        .unwrap();
    assert!(removed.secrets_set.is_empty());
}

#[tokio::test]
async fn settings_and_roles_are_checked() {
    let s = setup().await;
    let store = s.connections.store();
    let integration = fake(&s);
    let create = |name: &'static str, roles: &'static [Role], settings| {
        let store = store.clone();
        let integration = integration.clone();
        async move { store.create(integration.as_ref(), name, roles, settings).await }
    };
    assert!(matches!(create("F", &[Role::Notifier], json!({})).await, Err(StoreError::Settings(_))), "region needed");
    assert!(matches!(create("F", &[Role::Notifier], json!({ "region": 1 })).await, Err(StoreError::Settings(_))));
    assert!(matches!(create("F", &[], json!({ "region": "eu" })).await, Err(StoreError::NoRoles)));
    assert!(matches!(create("F", &[Role::Source], json!({ "region": "eu" })).await, Err(StoreError::Role { .. })));
    assert!(matches!(create("  ", &[Role::Notifier], json!({ "region": "eu" })).await, Err(StoreError::Name)));
    let wrong = create("F", &[Role::Notifier], json!({ "region": "eu", "token": 12345 })).await.unwrap_err();
    assert!(!wrong.to_string().contains("12345"), "{wrong}");
}

#[tokio::test]
async fn an_open_connection_reports_its_health() {
    let s = setup().await;
    let mut changes = s.connections.health().changes();
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu", "token": "hunter2" }))
        .await
        .unwrap();
    let summary = s.connections.open(info.id).await.unwrap();
    assert_eq!(summary.facts[0].key, "found_items");
    assert!(s.connections.get(info.id).is_some());
    assert_eq!(changes.recv().await.unwrap().health, Some(Health::Online));

    s.online.store(false, Ordering::SeqCst);
    s.connections.check_health().await;
    let change = changes.recv().await.unwrap();
    assert_eq!(change.connection, info.id);
    assert!(
        matches!(&change.health, Some(Health::Offline { reason, since }) if reason.key == "unreachable" && *since == 1_795_000_000_000),
        "{change:?}"
    );

    s.connections.close(info.id).await;
    assert!(s.connections.get(info.id).is_none());
    assert_eq!(s.connections.health().get(info.id), None);
    assert_eq!(changes.recv().await.unwrap().health, None, "its removal is sent too");
    assert_eq!(s.seen.closed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_connection_that_couldnt_open_is_tried_again_at_the_next_check() {
    let s = setup().await;
    let store = s.connections.store();
    let integration = fake(&s);
    let info =
        store.create(integration.as_ref(), "Fake", &[Role::Notifier], json!({ "region": "nowhere" })).await.unwrap();
    assert!(s.connections.open(info.id).await.is_err());
    // The service comes back (here, by being set right).
    store.update(info.id, integration.as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu" })).await.unwrap();
    s.connections.check_health().await;
    assert!(s.connections.get(info.id).is_some());
    assert_eq!(s.connections.health().get(info.id), Some(Health::Online));
}

#[tokio::test]
async fn a_reopen_that_fails_closes_what_was_open() {
    let s = setup().await;
    let store = s.connections.store();
    let integration = fake(&s);
    let info = store.create(integration.as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu" })).await.unwrap();
    s.connections.open(info.id).await.unwrap();
    store
        .update(info.id, integration.as_ref(), "Fake", &[Role::Notifier], json!({ "region": "nowhere" }))
        .await
        .unwrap();
    assert!(s.connections.open(info.id).await.is_err());
    assert!(s.connections.get(info.id).is_none(), "the old settings aren't left working");
    assert_eq!(s.seen.closed.load(Ordering::SeqCst), 1);
    s.connections.check_health().await;
    assert!(matches!(s.connections.health().get(info.id), Some(Health::Offline { .. })), "and it stays offline");
}

#[tokio::test]
async fn nothing_opens_once_the_server_stops() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu" }))
        .await
        .unwrap();
    s.connections.open(info.id).await.unwrap();
    s.connections.close_all().await;
    assert_eq!(s.seen.closed.load(Ordering::SeqCst), 1);
    assert!(matches!(s.connections.open(info.id).await, Err(OpenFailed::Stopping)));
    assert!(s.connections.get(info.id).is_none());
}

#[tokio::test]
async fn a_connection_that_cant_open_is_offline_with_why() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "nowhere" }))
        .await
        .unwrap();
    let failed = s.connections.open(info.id).await.unwrap_err();
    assert!(matches!(failed, OpenFailed::Open(_)), "{failed:?}");
    let health = s.connections.health().get(info.id).unwrap();
    assert!(matches!(health, Health::Offline { reason, .. } if reason.key == "no_such_region"));
    assert!(matches!(s.connections.open(Uuid::from_u128(1)).await, Err(OpenFailed::NotFound)));
}

#[tokio::test]
async fn secrets_sealed_with_another_key_cant_be_read() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu", "token": "hunter2" }))
        .await
        .unwrap();
    let other = connections_with(&s.db, &s.context, &s._dir, &s.seen, &s.online, [10; 32]);
    let failed = other.open(info.id).await.unwrap_err();
    assert!(matches!(failed, OpenFailed::Store(StoreError::Unreadable(_))), "{failed:?}");
    let health = other.health().get(info.id).unwrap();
    assert!(matches!(health, Health::Offline { reason, .. } if reason.key == "secrets_unreadable"));
}

#[tokio::test]
async fn a_removed_connection_takes_its_secrets_with_it() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu", "token": "hunter2" }))
        .await
        .unwrap();
    assert!(s.connections.store().delete(info.id).await.unwrap());
    assert!(!s.connections.store().delete(info.id).await.unwrap());
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM connection_secrets").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(left, 0);
}

/// An integration whose key the build carries, as TMDB's may.
struct Carried;

impl Integration for Carried {
    fn id(&self) -> &'static str {
        "carried"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::MetadataProvider]
    }

    fn config_schema(&self) -> Schema {
        Schema::try_from(json!({
            "type": "object",
            "properties": { "key": { "type": "string", "writeOnly": true } },
            "additionalProperties": false
        }))
        .unwrap()
    }

    fn built_in_secrets(&self) -> Vec<&'static str> {
        vec!["key"]
    }

    fn open<'a>(&'a self, _: ConnectionContext, _: Config, _: Secrets) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async {
            let online = Arc::new(AtomicBool::new(true));
            let seen = Arc::new(Seen::default());
            Ok(Opened { connection: Arc::new(FakeConnection { online, seen }), summary: Summary { facts: Vec::new() } })
        })
    }
}

#[tokio::test]
async fn an_integration_whose_key_the_build_carries_gets_a_connection_once() {
    let s = setup().await;
    let dir = tempfile::tempdir().unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(Carried)).unwrap();
    registry.register(fake(&s)).unwrap();
    let connections =
        Connections::new(s.context.clone(), s.db.clone(), registry, SecretKey::derive(&[9; 32]), dir.path().to_owned());
    let added = connections.add_built_in().await.unwrap();
    assert_eq!(added.len(), 1, "only the one with a key carried");
    let saved = connections.store().list().await.unwrap();
    assert_eq!((saved[0].integration.as_str(), saved[0].roles.as_slice()), ("carried", &[Role::MetadataProvider][..]));
    assert!(saved[0].secrets_set.is_empty(), "the carried key is never saved");
    assert!(connections.add_built_in().await.unwrap().is_empty(), "once");
}

#[tokio::test]
async fn only_a_secrets_last_four_characters_are_read_back() {
    let s = setup().await;
    let store = s.connections.store();
    let long = store
        .create(fake(&s).as_ref(), "Long", &[Role::Notifier], json!({ "region": "eu", "token": "abcdefghijklmnop" }))
        .await
        .unwrap();
    assert_eq!(
        store.secret_endings(long.id, &["token"]).await.unwrap(),
        [("token".to_owned(), "mnop".to_owned())].into()
    );
    assert!(store.secret_endings(long.id, &[]).await.unwrap().is_empty(), "only a secret that may be shown");
    let short = store
        .create(fake(&s).as_ref(), "Short", &[Role::Notifier], json!({ "region": "eu", "token": "hunter2" }))
        .await
        .unwrap();
    assert!(store.secret_endings(short.id, &["token"]).await.unwrap().is_empty(), "too much of a short one");
    assert!(store.secret_endings(Uuid::from_u128(9), &["token"]).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_change_that_doesnt_open_is_put_back() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu", "token": "first-token-here" }))
        .await
        .unwrap();
    s.connections.open(info.id).await.unwrap();
    let open = s.connections.get(info.id).unwrap();
    let changed = s.connections.change(info.id, None, json!({ "region": "nowhere", "token": "second-token" })).await;
    assert!(matches!(changed, Err(OpenFailed::Open(_))), "{changed:?}");
    let kept = s.connections.store().get(info.id).await.unwrap().unwrap();
    assert_eq!(kept.config["region"], "eu");
    assert!(Arc::ptr_eq(&s.connections.get(info.id).unwrap(), &open), "what was open stays open");
    assert_eq!(s.connections.health().get(info.id), Some(Health::Online));

    let (renamed, _) = s.connections.change(info.id, Some("Renamed"), json!({ "region": "us" })).await.unwrap();
    assert_eq!(renamed.name, "Renamed");
    assert_eq!(s.seen.token.lock().unwrap().as_deref(), Some("first-token-here"), "a secret not sent stays");
    let (again, _) = s.connections.change(info.id, Some("Again"), json!({})).await.unwrap();
    assert_eq!((again.name.as_str(), &again.config["region"]), ("Again", &json!("us")), "a setting not sent stays");

    // A setting saved before the integration let it go doesn't hold a
    // change up: it goes.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE connections SET config = json_set(config, '$.gone', 1) WHERE id = ?1")
        .bind(info.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(s.connections.store().get(info.id).await.unwrap().unwrap().config.contains_key("gone"));
    let refused = s.connections.change(info.id, Some("Never"), json!({ "region": "nowhere" })).await;
    assert!(matches!(refused, Err(OpenFailed::Open(_))), "{refused:?}");
    let back = s.connections.store().get(info.id).await.unwrap().unwrap();
    assert_eq!((back.name.as_str(), &back.config["region"]), ("Again", &json!("us")), "put back all the same");
    let (later, _) = s.connections.change(info.id, Some("Later"), json!({})).await.unwrap();
    assert!(!later.config.contains_key("gone"), "{:?}", later.config);

    // Two changes at once, one that doesn't open: the one that does holds,
    // whichever comes first; the other is never put back over it.
    let (bad, good) = tokio::join!(
        s.connections.change(info.id, None, json!({ "region": "nowhere" })),
        s.connections.change(info.id, None, json!({ "region": "eu" })),
    );
    assert!(bad.is_err() && good.is_ok());
    assert_eq!(s.connections.store().get(info.id).await.unwrap().unwrap().config["region"], "eu");
    let missing = s.connections.change(Uuid::from_u128(9), None, json!({})).await;
    assert!(matches!(missing, Err(OpenFailed::NotFound)));
}

/// Waits, a few seconds at most, for what happens in the background.
async fn until(done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

#[tokio::test]
async fn a_change_that_doesnt_open_answers_before_its_put_back_opens() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu" }))
        .await
        .unwrap();
    // Saved but not open, as one that couldn't open at start; its settings
    // take as long as they like to open.
    *s.seen.slow.lock().unwrap() = Some("eu".into());
    let changed = tokio::time::timeout(
        Duration::from_secs(5),
        s.connections.change(info.id, None, json!({ "region": "nowhere" })),
    )
    .await
    .expect("answered without waiting for what it had to open again");
    assert!(matches!(changed, Err(OpenFailed::Open(_))), "{changed:?}");
    assert_eq!(s.connections.store().get(info.id).await.unwrap().unwrap().config["region"], "eu", "put back");

    // A change after it isn't held up by it, nor overtaken: what it opens
    // stays open when the one put back opens after.
    let (_, _) =
        tokio::time::timeout(Duration::from_secs(5), s.connections.change(info.id, None, json!({ "region": "us" })))
            .await
            .expect("not held up")
            .unwrap();
    let open = s.connections.get(info.id).unwrap();
    let closed = s.seen.closed.load(Ordering::SeqCst);
    s.seen.gate.add_permits(1);
    until(|| s.seen.closed.load(Ordering::SeqCst) > closed).await;
    assert!(Arc::ptr_eq(&s.connections.get(info.id).unwrap(), &open), "the later change's connection stays");
    assert_eq!(s.connections.store().get(info.id).await.unwrap().unwrap().config["region"], "us");
}

#[tokio::test]
async fn an_open_that_failed_doesnt_hold_back_an_earlier_one_that_opened() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu" }))
        .await
        .unwrap();
    *s.seen.slow.lock().unwrap() = Some("eu".into());
    let first = tokio::spawn({
        let connections = s.connections.clone();
        async move { connections.open(info.id).await }
    });
    // Waiting in the integration's open.
    until(|| s.seen.roles.lock().unwrap().len() == 1).await;
    // A later open fails meanwhile, as a retry might for a moment.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE connections SET config = json_set(config, '$.region', 'nowhere') WHERE id = ?1")
        .bind(info.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(s.connections.open(info.id).await.is_err());
    s.seen.gate.add_permits(1);
    assert!(first.await.unwrap().is_ok());
    assert!(s.connections.get(info.id).is_some(), "the one that opened holds");
    assert_eq!(s.connections.health().get(info.id), Some(Health::Online));
}

#[tokio::test]
async fn a_connection_closed_while_it_opens_again_stays_closed() {
    let s = setup().await;
    let info = s
        .connections
        .store()
        .create(fake(&s).as_ref(), "Fake", &[Role::Notifier], json!({ "region": "eu" }))
        .await
        .unwrap();
    *s.seen.slow.lock().unwrap() = Some("eu".into());
    // Not open, so the change that's put back opens it again, slowly.
    let changed = s.connections.change(info.id, None, json!({ "region": "nowhere" })).await;
    assert!(changed.is_err());
    until(|| s.seen.roles.lock().unwrap().len() == 1).await;
    let closed = s.seen.closed.load(Ordering::SeqCst);
    // Removed, as the API removes it: from the store, then closed.
    s.connections.store().delete(info.id).await.unwrap();
    s.connections.close(info.id).await;
    s.seen.gate.add_permits(1);
    until(|| s.seen.closed.load(Ordering::SeqCst) > closed).await;
    assert!(s.connections.get(info.id).is_none());
    assert!(s.connections.health().get(info.id).is_none());
}
