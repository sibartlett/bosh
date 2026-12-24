//! Settings → Logs (ops.md#logs): reading the logs back, one request's
//! lines, copying with placeholders, raising an area's level.

#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use logs::{Level, Line, Log};
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use crate::Served;

pub const PASSWORD: &str = "correct horse battery";
const NAME: &str = "Samwise Gardenfield";
const TMDB_KEY: &str = "0123456789abcdef0123456789abcdef";

pub struct Server {
    dir: tempfile::TempDir,
    pub api: Served,
    pub clock: Arc<ManualClock>,
    accounts: Accounts,
    levels: logs::Levels,
    applied: Arc<Mutex<Vec<String>>>,
    _tmdb: metadata_tmdb::fake::FakeTmdb,
}

pub async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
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
    let applied = Arc::new(Mutex::new(Vec::new()));
    let seen = applied.clone();
    let levels = logs::Levels::new(
        "info",
        logs::levels::TRANSCODER_LEVELS,
        Arc::new(move |filter: tracing_subscriber::EnvFilter| seen.lock().unwrap().push(filter.to_string())),
    );
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog::Catalog::new(context, db),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_logs(dir.path().to_path_buf(), levels.clone());
    Server { dir, api: api.into(), clock, accounts, levels, applied, _tmdb: tmdb }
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

    /// The owner, set up, signed in and confirmed: their cookie.
    pub async fn owner(&self) -> String {
        let code = self.accounts.setup_code().await.unwrap().unwrap();
        let body = json!({ "code": code, "name": NAME, "password": PASSWORD });
        let response = self.send(Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = cookie(&response);
        let confirm = json!({ "password": PASSWORD });
        let confirmed = self.send(Method::POST, "/api/v1/auth/confirm", Some(&cookie), Some(confirm)).await;
        assert_eq!(confirmed.status(), StatusCode::NO_CONTENT);
        cookie
    }

    fn write(&self, log: Log, lines: &[Line]) {
        let path = logs::read::path_of(self.dir.path(), log);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: String = lines.iter().map(|l| l.to_json() + "\n").collect();
        std::fs::write(path, text).unwrap();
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

fn line(second: u32, level: Level, area: &str, message: &str, request: Option<&str>) -> Line {
    Line {
        time: format!("2026-12-02T10:12:{second:02}.000Z"),
        level,
        area: area.into(),
        target: area.into(),
        message: message.into(),
        fields: Map::new(),
        request: request.map(str::to_owned),
        route: request.map(|_| "GET /api/v1/libraries/{id}".to_owned()),
    }
}

const REQUEST: &str = "0193b2d4-0000-7000-8000-000000000001";

#[tokio::test]
async fn an_administrator_reads_the_logs_and_others_dont() {
    let s = server().await;
    let owner = s.owner().await;
    s.write(
        Log::Server,
        &[
            line(1, Level::Info, "scan", "scan started", None),
            line(2, Level::Warn, "scan", "a folder can't be read: /media/Films/Heat", Some(REQUEST)),
            line(3, Level::Error, "live", "the guide can't be fetched", None),
            line(4, Level::Debug, "scan", "walked", None),
        ],
    );
    s.write(Log::Transcoder, &[line(3, Level::Info, "probing", "probed", Some(REQUEST))]);

    let page = json(s.send(Method::GET, "/api/v1/server/logs", Some(&owner), None).await).await;
    let messages: Vec<&str> =
        page["lines"].as_array().unwrap().iter().map(|l| l["message"].as_str().unwrap()).collect();
    assert_eq!(
        messages,
        ["scan started", "a folder can't be read: /media/Films/Heat", "the guide can't be fetched", "walked"]
    );
    assert_eq!(page["counts"], json!({ "errors": 1, "warnings": 1, "all": 4 }));
    assert_eq!(page["file"], "logs/bosh.log");
    assert_eq!(page["reaches"], "2026-12-02T10:12:01.000Z");

    let warned = json(s.send(Method::GET, "/api/v1/server/logs?level=warn&area=scan", Some(&owner), None).await).await;
    assert_eq!(warned["lines"].as_array().unwrap().len(), 1);
    assert_eq!(warned["counts"]["all"], 3, "every Scan line, whatever its level");
    let paged = json(s.send(Method::GET, "/api/v1/server/logs?limit=2", Some(&owner), None).await).await;
    let earlier = paged["earlier"].as_str().unwrap();
    let before =
        json(s.send(Method::GET, &format!("/api/v1/server/logs?limit=2&before={earlier}"), Some(&owner), None).await)
            .await;
    assert_eq!(before["lines"][0]["message"], "scan started");
    assert!(before.get("earlier").is_none());

    let bad = s.send(Method::GET, "/api/v1/server/logs?area=probing", Some(&owner), None).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "Probing is the transcoder's");
    let transcoder = json(s.send(Method::GET, "/api/v1/server/logs?log=transcoder", Some(&owner), None).await).await;
    assert_eq!(transcoder["transcoder_connected"], false);

    // One request, from both logs, oldest first.
    let one =
        json(s.send(Method::GET, &format!("/api/v1/server/logs/requests/{REQUEST}"), Some(&owner), None).await).await;
    let logs: Vec<&str> = one["lines"].as_array().unwrap().iter().map(|l| l["log"].as_str().unwrap()).collect();
    assert_eq!(logs, ["server", "transcoder"]);
    assert_eq!(one["lines"][0]["route"], "GET /api/v1/libraries/{id}");

    // Copied for a support request: the path is a placeholder.
    let copied = s.send(Method::GET, "/api/v1/server/logs?as=support&level=warn", Some(&owner), None).await;
    assert!(copied.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/plain"));
    let copied = text(copied).await;
    assert!(copied.contains("can't be read: path-1") && !copied.contains("/media"), "{copied}");
    assert!(copied.contains("request=id-1") && !copied.contains(REQUEST), "{copied}");

    // Errors carry their request id, for "See it in the log".
    let refused = s.send(Method::GET, "/api/v1/server/logs?level=loud", Some(&owner), None).await;
    let body = json(refused).await;
    assert_eq!(body["code"], "bad_request");
    assert!(body["request_id"].as_str().is_some_and(|id| id.len() == 36), "{body}");
    let nobody = s.send(Method::GET, "/api/v1/server/logs", None, None).await;
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_area_logs_more_for_an_hour() {
    let s = server().await;
    let owner = s.owner().await;
    let raised = s
        .send(
            Method::POST,
            "/api/v1/server/logs/levels",
            Some(&owner),
            Some(json!({ "log": "server", "area": "scan", "level": "debug" })),
        )
        .await;
    assert_eq!(raised.status(), StatusCode::OK);
    let raised = json(raised).await;
    assert_eq!(raised["raised"][0]["area"], "scan");
    assert_eq!(raised["raised"][0]["until"], "2026-11-18T12:06:40Z", "an hour from now");
    assert!(s.applied.lock().unwrap().last().unwrap().contains("scan=debug"));
    let again = s
        .send(
            Method::POST,
            "/api/v1/server/logs/levels",
            Some(&owner),
            Some(json!({ "log": "server", "area": "scan", "level": "debug" })),
        )
        .await;
    assert_eq!(json(again).await["raised"][0]["until"], "2026-11-18T13:06:40Z", "another hour");

    let probing = s
        .send(
            Method::POST,
            "/api/v1/server/logs/levels",
            Some(&owner),
            Some(json!({ "log": "transcoder", "area": "probing", "level": "trace" })),
        )
        .await;
    assert_eq!(probing.status(), StatusCode::OK);
    assert!(s.levels.transcoder_filter().borrow().contains("bosh_transcoder::probe=trace"));
    let wrong = s
        .send(
            Method::POST,
            "/api/v1/server/logs/levels",
            Some(&owner),
            Some(json!({ "log": "server", "level": "error" })),
        )
        .await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST, "more detail is debug or trace");

    let lowered = s.send(Method::DELETE, "/api/v1/server/logs/levels?log=server&area=scan", Some(&owner), None).await;
    let lowered = json(lowered).await;
    assert_eq!(lowered["raised"].as_array().unwrap().len(), 1, "the transcoder's stays");
    assert!(!s.applied.lock().unwrap().last().unwrap().contains("scan=debug"));
    let levels = json(s.send(Method::GET, "/api/v1/server/logs/levels", Some(&owner), None).await).await;
    assert_eq!(levels["configured"], "info");
}
