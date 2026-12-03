//! OPS-2 (ops.md#logs): a whole scenario written to the log at trace
//! level leaves no secret and no person's name in it. Its own test
//! program, so its logging is the only logging.

#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::sync::{Arc, Mutex};

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use logs::{Line, Log};
use serde_json::{Value, json};
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

const PASSWORD: &str = "correct horse battery";
const NEW_PASSWORD: &str = "a much longer passphrase now";
const NAME: &str = "Samwise Gardenfield";
const TMDB_KEY: &str = "0123456789abcdef0123456789abcdef";

struct Server {
    _dir: tempfile::TempDir,
    api: Api,
    accounts: Accounts,
    _tmdb: metadata_tmdb::fake::FakeTmdb,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let accounts = Accounts::new(context.clone(), db.clone());
    let tmdb = metadata_tmdb::fake::FakeTmdb::start(TMDB_KEY, Vec::new()).await;
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(metadata_tmdb::Tmdb::at(tmdb.api()))).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog::Catalog::new(context, db),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    );
    Server { _dir: dir, api, accounts, _tmdb: tmdb }
}

impl Server {
    async fn send(&self, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let body = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

async fn text(response: Response) -> String {
    String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
}

async fn json(response: Response) -> Value {
    serde_json::from_str(&text(response).await).unwrap_or(Value::Null)
}

/// Where the scenario's lines go.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Captured;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// OPS-2: a whole scenario at trace level (setup, a wrong password,
/// signing in, confirming, a connection with a key, an app password, an
/// invitation and its acceptance, a changed password) leaves no secret and
/// no person's name in the log.
#[tokio::test]
async fn the_log_at_trace_level_holds_no_secret_and_no_name() {
    let captured = Captured::default();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let subscriber = tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new("trace"))
        .with(logs::JsonLines::new(Log::Server, clock, captured.clone()));
    // For the whole process: nextest gives this test one of its own. (Under
    // `cargo test` the other api tests share it and log here too.)
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let s = server().await;
    let mut secrets = vec![PASSWORD.to_owned(), NEW_PASSWORD.to_owned(), TMDB_KEY.to_owned(), NAME.to_owned()];
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    secrets.push(code.clone());
    let setup = s
        .send(
            Method::POST,
            "/api/v1/auth/setup",
            None,
            Some(json!({ "code": code, "name": NAME, "password": PASSWORD })),
        )
        .await;
    assert_eq!(setup.status(), StatusCode::OK);
    let wrong = s
        .send(Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": NAME, "password": "not the password" })))
        .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    secrets.push("not the password".to_owned());
    let signed_in =
        s.send(Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": NAME, "password": PASSWORD }))).await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let owner = cookie(&signed_in);
    secrets.push(owner.split_once('=').unwrap().1.to_owned());
    let confirmed =
        s.send(Method::POST, "/api/v1/auth/confirm", Some(&owner), Some(json!({ "password": PASSWORD }))).await;
    assert_eq!(confirmed.status(), StatusCode::NO_CONTENT);

    let added = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(&owner),
            Some(json!({ "integration": "tmdb", "settings": { "api_key": TMDB_KEY } })),
        )
        .await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let app =
        s.send(Method::POST, "/api/v1/account/app-passwords", Some(&owner), Some(json!({ "name": "Kodi" }))).await;
    assert!(app.status().is_success(), "{}", app.status());
    let app = json(app).await;
    secrets.push(app["password"].as_str().unwrap().to_owned());
    let invited = s
        .send(Method::POST, "/api/v1/invitations", Some(&owner), Some(json!({ "role": "member", "note": "Priya" })))
        .await;
    assert_eq!(invited.status(), StatusCode::CREATED);
    let invitation = json(invited).await;
    let invite_code = invitation["code"].as_str().unwrap().to_owned();
    secrets.push(invite_code.clone());
    let joined = s
        .send(
            Method::POST,
            "/api/v1/auth/invitations/accept",
            None,
            Some(json!({ "code": invite_code, "name": "Priya Ramaswamy", "password": PASSWORD })),
        )
        .await;
    assert_eq!(joined.status(), StatusCode::OK);
    secrets.push("Priya Ramaswamy".to_owned());
    let changed = s
        .send(
            Method::POST,
            "/api/v1/account/password",
            Some(&owner),
            Some(json!({ "current": PASSWORD, "new": NEW_PASSWORD })),
        )
        .await;
    assert_eq!(changed.status(), StatusCode::NO_CONTENT);

    let log = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("\"level\":\"trace\""), "the scenario wrote at trace level:\n{log}");
    assert!(log.contains("POST /api/v1/auth/setup"), "{log}");
    for line in log.lines() {
        assert!(serde_json::from_str::<Line>(line).is_ok(), "every line is one: {line}");
    }
    for secret in &secrets {
        assert!(!log.contains(secret.as_str()), "the log holds {secret:?}:\n{log}");
    }
}
