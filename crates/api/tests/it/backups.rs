//! Backups and restoring through the API (ops.md#backups, #restoring): a
//! server with an account, a library, people's data, settings and a
//! connection's secret backs up, and a new one restores it whole at its
//! first start; restoring on a running server backs up first and asks for a
//! restart; members and tokens are refused.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, SessionAuth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::Response;
use backups::{Backups, KeyPair, Kind, Upload};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use metadata_tmdb::fake::{FakeMovie, FakeTmdb};
use serde_json::{Value, json};
use sqlx::Row;
use tower::ServiceExt;
use uuid::Uuid;

const TMDB_KEY: &str = "0123456789abcdef0123456789abcdef";
const PASSPHRASE: &str = "the household's own words";
const PASSWORD: &str = "a strong password for sam";

struct Node {
    data: std::path::PathBuf,
    db: db::Db,
    accounts: accounts::Accounts,
    connections: integrations::Connections,
    backups: Backups,
    api: Api,
    jobs: jobs::Jobs,
    restart: tokio::sync::watch::Receiver<bool>,
}

impl Drop for Node {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

pub(crate) fn uploads(catalog: catalog::Catalog) -> backups::UploadsFn {
    Arc::new(move || {
        let catalog = catalog.clone();
        Box::pin(async move {
            let hashes = catalog.uploaded_pictures().await?;
            Ok(hashes.iter().filter_map(|h| Upload::blob(h)).collect())
        })
    })
}

/// A server in `data` with `keys`, as `bosh run` puts it together, signed
/// in by `auth` (its own sessions when `None`).
async fn node(data: &Path, keys: &KeyPair, fake: &FakeTmdb, auth: Option<Arc<dyn Auth>>) -> Node {
    node_with(data, keys, fake, auth, None).await
}

/// As [`node`], with the backups folder the environment sets.
async fn node_with(
    data: &Path,
    keys: &KeyPair,
    fake: &FakeTmdb,
    auth: Option<Arc<dyn Auth>>,
    folder: Option<std::path::PathBuf>,
) -> Node {
    let db = db::Db::open(&data.join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(metadata_tmdb::Tmdb::at(fake.api()))).unwrap();
    let connections = integrations::Connections::new(
        Context::system(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&keys.secret),
        data.join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let backups = Backups::new(context.clone(), db.clone(), data, folder, Some(keys.clone()), uploads(catalog.clone()));
    let [daily, now] = backups::jobs::handlers(&backups);
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(daily).handler(now).build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let auth = auth.unwrap_or_else(|| Arc::new(SessionAuth::new(accounts.clone())));
    let (restart_tx, restart) = tokio::sync::watch::channel(false);
    let api = Api::new(context, db.clone(), accounts.clone(), catalog, connections.clone(), jobs.clone(), auth)
        .with_backups(backups.clone(), restart_tx);
    Node { data: data.to_owned(), db, accounts, connections, backups, api, jobs, restart }
}

impl Node {
    async fn send(&self, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn upload(&self, uri: &str, headers: &[(&str, &str)], bytes: Vec<u8>) -> Response {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header("x-requested-with", "web")
            .header("content-type", "application/octet-stream");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.api.router().oneshot(request.body(Body::from(bytes)).unwrap()).await.unwrap()
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

fn write_keys(data: &Path, keys: &KeyPair) {
    std::fs::write(data.join("identity.key"), keys.identity.as_ref()).unwrap();
    std::fs::write(data.join("secret.key"), keys.secret.as_ref()).unwrap();
}

/// Every table's rows, as text, but those a backup or a restart changes.
async fn everything(db: &db::Db) -> BTreeMap<String, Vec<String>> {
    // A backup job's run is kept as it ends, after the backup was made;
    // a restore notes the backup it came from.
    const CHANGING: [&str; 9] = [
        "restored_backups",
        "sessions",
        "jellyfin_tokens",
        "backup_runs",
        "jobs",
        "schedule_runs",
        "job_runs",
        "job_kind_checks",
        "_sqlx_migrations",
    ];
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )
    .fetch_all(db.read())
    .await
    .unwrap();
    let mut all = BTreeMap::new();
    for table in tables.into_iter().filter(|t| !CHANGING.contains(&t.as_str())) {
        let query = format!("SELECT quote(t.rowid), * FROM \"{table}\" AS t");
        let rows = match sqlx::query(sqlx::AssertSqlSafe(query)).fetch_all(db.read()).await {
            Ok(rows) => rows,
            // A table without rowids.
            Err(_) => sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM \"{table}\"")))
                .fetch_all(db.read())
                .await
                .unwrap(),
        };
        let mut text: Vec<String> = rows
            .iter()
            .map(|row| {
                (0..row.len())
                    .map(|i| {
                        row.try_get::<Option<i64>, _>(i)
                            .map(|v| format!("{v:?}"))
                            .or_else(|_| row.try_get::<Option<String>, _>(i).map(|v| format!("{v:?}")))
                            .or_else(|_| row.try_get::<Option<Vec<u8>>, _>(i).map(|v| format!("{v:?}")))
                            .or_else(|_| row.try_get::<Option<f64>, _>(i).map(|v| format!("{v:?}")))
                            .unwrap()
                    })
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect();
        text.sort();
        all.insert(table, text);
    }
    all
}

#[tokio::test]
async fn a_new_server_restores_a_backup_whole() {
    let fake = FakeTmdb::start(TMDB_KEY, vec![FakeMovie::new(949, "Heat", "1995-12-15")]).await;
    let old_dir = tempfile::tempdir().unwrap();
    let old_keys = KeyPair::new([11; 32], [12; 32]);
    write_keys(old_dir.path(), &old_keys);
    let old = node(old_dir.path(), &old_keys, &fake, None).await;

    // Set up, signed in with the server's own session.
    let code = old.accounts.setup_code().await.unwrap().unwrap();
    let set_up = old
        .send(
            Method::POST,
            "/api/v1/auth/setup",
            None,
            Some(json!({ "code": code, "name": "sam", "password": PASSWORD })),
        )
        .await;
    assert_eq!(set_up.status(), StatusCode::OK);
    let cookie = set_up.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let cookie = Some(cookie.as_str());
    let named =
        old.send(Method::PATCH, "/api/v1/server/settings", cookie, Some(json!({ "name": "Sam's server" }))).await;
    assert_eq!(named.status(), StatusCode::OK);
    let media = tempfile::tempdir().unwrap();
    let library = old
        .send(
            Method::POST,
            "/api/v1/libraries",
            cookie,
            Some(
                json!({ "name": "Films", "kind": "movies", "locations": [{ "root": media.path().to_str().unwrap() }] }),
            ),
        )
        .await;
    assert_eq!(library.status(), StatusCode::CREATED, "{}", json(library).await);
    let added = old
        .send(
            Method::POST,
            "/api/v1/connections",
            cookie,
            Some(json!({ "integration": "tmdb", "settings": { "api_key": TMDB_KEY } })),
        )
        .await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let connection: Uuid = json(added).await["connection"]["id"].as_str().unwrap().parse().unwrap();
    // People's data on a work, and a poster the owner uploaded.
    let poster = b"the owner's own poster".to_vec();
    let hash: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&poster).iter().map(|b| format!("{b:02x}")).collect()
    };
    std::fs::create_dir_all(old.data.join("blobs").join(&hash[..2])).unwrap();
    std::fs::write(old.data.join("blobs").join(&hash[..2]).join(&hash), &poster).unwrap();
    let me = json(old.send(Method::GET, "/api/v1/me", cookie, None).await).await;
    let profile: Uuid = me["profile"]["id"].as_str().unwrap().parse().unwrap();
    let work = Uuid::from_u128(949);
    let mut tx = old.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Heat', 'heat', 'provider', 1)",
    )
    .bind(work)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO progress (profile_id, work_id, position, updated, seq) VALUES (?1, ?2, 600000, 1, 1)")
        .bind(profile)
        .bind(work)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO work_states (profile_id, work_id, rating, listed, seq) VALUES (?1, ?2, 9, 1, 1)")
        .bind(profile)
        .bind(work)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO artwork (id, work_id, kind, source, blob, chosen) VALUES (X'0A', ?1, 'poster', 'owner', ?2, 1)",
    )
    .bind(work)
    .bind(format!("blob:{hash}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let set = old
        .send(Method::PUT, "/api/v1/server/backups/passphrase", cookie, Some(json!({ "passphrase": PASSPHRASE })))
        .await;
    assert_eq!(set.status(), StatusCode::OK);
    assert!(!json(set).await.to_string().contains(PASSPHRASE));

    // Back up now, as Settings does, then wait for it.
    let queued = old.send(Method::POST, "/api/v1/server/backups", cookie, None).await;
    assert_eq!(queued.status(), StatusCode::ACCEPTED);
    let mut page = Value::Null;
    for _ in 0..500 {
        page = json(old.send(Method::GET, "/api/v1/server/backups", cookie, None).await).await;
        if page["backups"].as_array().is_some_and(|b| !b.is_empty()) && page["running"].is_null() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let backup = &page["backups"][0];
    assert_eq!(
        (backup["kind"].as_str(), backup["kept_as"].as_str()),
        (Some("manual"), Some("until_next_backup")),
        "{page}"
    );
    assert_eq!((backup["health"].as_str(), backup["keys"].as_bool()), (Some("checked"), Some(true)));
    assert_eq!(page["passphrase"]["current"], true);
    assert_eq!(page["daily_at"], "03:00");
    assert_eq!(page["watching"], 0, "no one's watching: a count, never who");
    let file = old.backups.folder().await.unwrap().join(backup["id"].as_str().unwrap());
    let before = everything(&old.db).await;

    // A new server, with keys of its own, restores it at its first start.
    let new_dir = tempfile::tempdir().unwrap();
    let new_keys = KeyPair::new([21; 32], [22; 32]);
    write_keys(new_dir.path(), &new_keys);
    let new = node(new_dir.path(), &new_keys, &fake, None).await;
    let code = new.accounts.setup_code().await.unwrap().unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let refused = new.upload("/api/v1/auth/setup/backups", &[("x-setup-code", "AAAA-AAAA-AAAA")], bytes.clone()).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN, "no code, no upload");
    let uploaded = new.upload("/api/v1/auth/setup/backups", &[("x-setup-code", &code)], bytes).await;
    assert_eq!(uploaded.status(), StatusCode::OK);
    let uploaded = json(uploaded).await;
    assert_eq!(uploaded["backup"]["server_name"], "Sam's server");
    assert_eq!(
        (uploaded["backup"]["keys"].as_bool(), uploaded["backup"]["opens"].as_str()),
        (Some(true), Some("current"))
    );
    let upload = uploaded["upload"].as_str().unwrap();
    let wrong = new
        .send(
            Method::POST,
            "/api/v1/auth/setup/restore",
            None,
            Some(json!({ "code": code, "upload": upload, "passphrase": "not the right words" })),
        )
        .await;
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(wrong).await["code"], "wrong_passphrase");
    let restored = new
        .send(
            Method::POST,
            "/api/v1/auth/setup/restore",
            None,
            Some(json!({ "code": code, "upload": upload, "passphrase": PASSPHRASE })),
        )
        .await;
    assert_eq!(restored.status(), StatusCode::ACCEPTED);
    let mut restart = new.restart.clone();
    tokio::time::timeout(std::time::Duration::from_secs(5), restart.wait_for(|&r| r)).await.unwrap().unwrap();
    new.db.close().await;
    drop(new);

    // The restart: the restore goes in place, and the server is the old one.
    assert!(backups::restore::finish_pending(new_dir.path()).unwrap());
    assert_eq!(std::fs::read(new_dir.path().join("secret.key")).unwrap(), [12; 32], "the backup's keys");
    assert_eq!(std::fs::read(new_dir.path().join("identity.key")).unwrap(), [11; 32]);
    assert_eq!(std::fs::read(new_dir.path().join("blobs").join(&hash[..2]).join(&hash)).unwrap(), poster);
    let back = node(new_dir.path(), &old_keys, &fake, None).await;
    assert_eq!(everything(&back.db).await, before, "the same data, every table");
    let noted: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM restored_backups").fetch_one(back.db.read()).await.unwrap();
    assert_eq!(noted, 1, "the restore is noted");
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(back.db.read()).await.unwrap();
    assert_eq!(sessions, 0);
    let me = back.send(Method::GET, "/api/v1/me", cookie, None).await;
    assert_eq!(me.status(), StatusCode::UNAUTHORIZED, "everyone signs in again");
    let signed_in = back
        .send(Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": "sam", "password": PASSWORD })))
        .await;
    assert_eq!(signed_in.status(), StatusCode::OK, "with the password they had then");
    // The connection's secret opens with the restored key: TMDB answers.
    back.connections.open(connection).await.unwrap();
    old.db.close().await;
}

#[tokio::test]
async fn restoring_on_a_running_server_backs_up_first_and_restarts() {
    let fake = FakeTmdb::start(TMDB_KEY, Vec::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let keys = KeyPair::new([1; 32], [2; 32]);
    let owner = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
    let s = node(dir.path(), &keys, &fake, Some(Arc::new(Signed(Some(owner))))).await;
    let made = s.backups.back_up(Kind::Daily).await.unwrap();
    let id = made.file_name().unwrap().to_str().unwrap();
    let checked = json(s.send(Method::GET, &format!("/api/v1/server/backups/{id}/check"), None, None).await).await;
    assert_eq!(checked["keys"], false);
    let missing =
        s.send(Method::POST, "/api/v1/server/backups/restore", None, Some(json!({ "backup": "bosh-x.backup" }))).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let traversal =
        s.send(Method::POST, "/api/v1/server/backups/restore", None, Some(json!({ "backup": "../bosh.db" }))).await;
    assert_eq!(traversal.status(), StatusCode::NOT_FOUND);
    let upload =
        s.send(Method::POST, "/api/v1/server/backups/restore", None, Some(json!({ "upload": "../../bosh" }))).await;
    assert_eq!(upload.status(), StatusCode::NOT_FOUND);
    let damaged = s.upload("/api/v1/server/backups/uploads", &[], b"not a backup".to_vec()).await;
    assert_eq!(damaged.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(damaged).await["code"], "backup_damaged");

    let restored = s.send(Method::POST, "/api/v1/server/backups/restore", None, Some(json!({ "backup": id }))).await;
    assert_eq!(restored.status(), StatusCode::ACCEPTED);
    let first = json(restored).await["backed_up_first"].as_str().unwrap().to_owned();
    assert!(first.ends_with("-before-restore.backup"), "{first}");
    assert!(dir.path().join("backups").join(&first).exists());
    let mut restart = s.restart.clone();
    tokio::time::timeout(std::time::Duration::from_secs(5), restart.wait_for(|&r| r)).await.unwrap().unwrap();
    assert!(dir.path().join(backups::restore::READY).join("bosh.db").exists());
    let page = json(s.send(Method::GET, "/api/v1/server/backups", None, None).await).await;
    assert_eq!(page["restoring"], "ready", "until the restart, the list says where the restore is");
    assert_eq!(page["restoring_keys"], false, "and that the server keeps its own keys");

    let settings = s
        .send(
            Method::PATCH,
            "/api/v1/server/backups/settings",
            None,
            Some(json!({ "daily_at": "04:30", "keep_daily": 10, "folder": "relative/path" })),
        )
        .await;
    assert_eq!(settings.status(), StatusCode::UNPROCESSABLE_ENTITY, "all or none");
    let settings = s
        .send(
            Method::PATCH,
            "/api/v1/server/backups/settings",
            None,
            Some(json!({ "daily_at": "04:30", "keep_daily": 10 })),
        )
        .await;
    assert_eq!(settings.status(), StatusCode::OK);
    let settings = json(settings).await;
    assert_eq!((settings["daily_at"].as_str(), settings["keep_daily"].as_u64()), (Some("04:30"), Some(10)));
    assert_eq!(settings["time_zone"], "UTC");
    s.db.close().await;
}

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

#[tokio::test]
async fn members_tokens_and_strangers_are_refused() {
    let fake = FakeTmdb::start(TMDB_KEY, Vec::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let keys = KeyPair::new([1; 32], [2; 32]);
    let member = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
    let owner = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
    let routes: [(Method, &str, Option<Value>); 7] = [
        (Method::GET, "/api/v1/server/backups", None),
        (Method::POST, "/api/v1/server/backups", None),
        (Method::PATCH, "/api/v1/server/backups/settings", Some(json!({ "daily_at": "01:00" }))),
        (Method::PUT, "/api/v1/server/backups/passphrase", Some(json!({ "passphrase": PASSPHRASE }))),
        (Method::POST, "/api/v1/server/backups/restore", Some(json!({ "backup": "bosh-x.backup" }))),
        (Method::GET, "/api/v1/server/backups/bosh-x.backup/check", None),
        (Method::POST, "/api/v1/server/backups/uploads", None),
    ];
    for (viewer, status) in [(None, StatusCode::UNAUTHORIZED), (Some(member), StatusCode::FORBIDDEN)] {
        let s = node(dir.path(), &keys, &fake, Some(Arc::new(Signed(viewer)))).await;
        for (method, uri, body) in routes.clone() {
            let answer = s.send(method.clone(), uri, None, body).await;
            assert_eq!(answer.status(), status, "{method} {uri}");
        }
        s.db.close().await;
    }
    // An administrator's token never restores or sets the passphrase.
    let s = node(dir.path(), &keys, &fake, Some(Arc::new(Signed(Some(owner))))).await;
    for uri in ["/api/v1/server/backups/passphrase", "/api/v1/server/backups/restore"] {
        let method = if uri.ends_with("passphrase") { Method::PUT } else { Method::POST };
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, "Bearer a-tool-token")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "passphrase": PASSPHRASE, "backup": "bosh-x.backup" }).to_string()))
            .unwrap();
        let answer = s.api.router().oneshot(request).await.unwrap();
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{uri}");
    }
    // A set-up server's first-start routes are closed.
    let answer = s.upload("/api/v1/auth/setup/backups", &[("x-setup-code", "AAAA-AAAA-AAAA")], Vec::new()).await;
    assert!(matches!(answer.status(), StatusCode::FORBIDDEN | StatusCode::CONFLICT), "{}", answer.status());
    s.db.close().await;
}

#[tokio::test]
async fn a_setup_code_still_held_once_an_account_exists_restores_nothing() {
    let fake = FakeTmdb::start(TMDB_KEY, Vec::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let keys = KeyPair::new([1; 32], [2; 32]);
    let s = node(dir.path(), &keys, &fake, None).await;
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    // An account made some other way than setting up, the code still held.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, password_hash, created) VALUES (X'01', 'sam', 'hash', 1)")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let answer = s.upload("/api/v1/auth/setup/backups", &[("x-setup-code", &code)], b"anything".to_vec()).await;
    assert_eq!(answer.status(), StatusCode::CONFLICT);
    s.db.close().await;
}

#[tokio::test]
async fn a_folder_the_environment_sets_is_shown_and_not_changed() {
    let fake = FakeTmdb::start(TMDB_KEY, Vec::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let keys = KeyPair::new([1; 32], [2; 32]);
    let owner = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
    let folder = dir.path().join("mounted");
    let s = node_with(dir.path(), &keys, &fake, Some(Arc::new(Signed(Some(owner)))), Some(folder.clone())).await;
    let read = async || json(s.send(Method::GET, "/api/v1/server/backups", None, None).await).await;
    let page = read().await;
    assert_eq!((&page["folder"], &page["folder_is_default"]), (&json!(folder), &json!(false)));
    assert_eq!(page["folder_set_by"], "environment");
    let problem = &page["folder_problem"];
    assert_eq!((&problem["reason"], &problem["reason_values"]), (&json!("no_folder"), &json!({ "folder": folder })));
    assert!(problem["error"].as_str().unwrap().contains("isn't there"), "{problem}");
    std::fs::create_dir(&folder).unwrap();
    assert!(read().await.get("folder_problem").is_none());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0, "the check leaves nothing");

    let change = async |body| s.send(Method::PATCH, "/api/v1/server/backups/settings", None, Some(body)).await;
    for body in [json!({ "folder": dir.path() }), json!({ "folder": null }), json!({ "folder": "", "keep_daily": 3 })] {
        let refused = change(body).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        let said = "The server's environment sets the backups folder, so it's changed there.";
        assert_eq!(json(refused).await["message"], said);
    }
    let page = json(change(json!({ "keep_daily": 3 })).await).await;
    assert_eq!((&page["keep_daily"], &page["folder"]), (&json!(3), &json!(folder)));
}

#[tokio::test]
async fn a_change_that_cant_be_made_says_which_field_and_why() {
    let fake = FakeTmdb::start(TMDB_KEY, Vec::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let keys = KeyPair::new([1; 32], [2; 32]);
    let owner = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
    let s = node(dir.path(), &keys, &fake, Some(Arc::new(Signed(Some(owner))))).await;
    for (change, field, words) in [
        (json!({ "keep_daily": 0 }), "keep_daily", "Keep 1 to 60 daily backups."),
        (json!({ "keep_weekly": 53 }), "keep_weekly", "Keep 0 to 52 weekly backups."),
        (json!({ "folder": "backups" }), "folder", "Enter a full path on the server."),
        (json!({ "daily_at": "25:00" }), "daily_at", "A time is HH:MM, 24-hour."),
    ] {
        let answer = s.send(Method::PATCH, "/api/v1/server/backups/settings", None, Some(change)).await;
        assert_eq!(answer.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = json(answer).await;
        assert_eq!(body["details"]["fields"][field], words, "{body}");
    }
    let short = s
        .send(Method::PUT, "/api/v1/server/backups/passphrase", None, Some(json!({ "passphrase": "too short" })))
        .await;
    assert_eq!(short.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(short).await["details"]["fields"]["passphrase"], "Use at least 12 characters.");
    let damaged = s.upload("/api/v1/server/backups/uploads", &[], b"not a backup".to_vec()).await;
    assert_eq!(
        json(damaged).await["message"],
        "This file isn't a Bosh backup, or it's damaged. Nothing was changed. Try another copy of it."
    );
}
