//! Moving in from Plex through the API (moving-in.md#the-api): an
//! administrator's own session only, Plex's errors in the API's shape, and
//! a move from a fake Plex from the sign-in to the report, with Home's
//! line while it runs and the token in no answer.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use moving_in::fake::{FakePlex, FakeState, FakeTitle, MACHINE};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

/// Whoever `x-test-viewer` names: `alex`, the owner, or `sam`, a member.
struct ByHeader {
    alex: Viewer,
}

const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: false };

impl Auth for ByHeader {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-test-viewer").and_then(|v| v.to_str().ok()) {
            Some("alex") => Some(self.alex),
            Some("sam") => Some(SAM),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    jobs: jobs::Jobs,
    api: Served,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

async fn server(fake: &FakePlex) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let films = media.path().join("Films/Arrival (2016)");
    std::fs::create_dir_all(&films).unwrap();
    std::fs::write(films.join("Arrival (2016).mkv"), b"arrival").unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let code = accounts.setup_code().await.unwrap().unwrap();
    let device = accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let me = accounts.setup(&code, "Alex", "a strong password for alex", None, &device).await.unwrap().me;
    let library = catalog
        .add_library(NewLibrary {
            name: "Films".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().join("Films").to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(library.locations[0].id, || false).await.unwrap();

    let backups = backups::Backups::new(
        context.clone(),
        db.clone(),
        dir.path(),
        None,
        Some(backups::KeyPair::new([1; 32], [2; 32])),
        Arc::new(|| Box::pin(async { Ok(Vec::new()) })),
    );
    let moving_in = moving_in::MovingIn::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        accounts.clone(),
        limits::ProfileLimits::new(context.clone(), db.clone()),
        backups.clone(),
        connections.clone(),
        fake.urls(),
    )
    .with_bases(vec![media.path().to_owned()]);
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(moving_in.handler()).handler(scanner).build();
    moving_in.set_jobs(jobs.clone());
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let alex = Viewer { account: me.account, profile: me.profile, admin: true };
    let (restart, _) = tokio::sync::watch::channel(false);
    let api = Api::new(context, db, accounts, catalog, connections, jobs.clone(), Arc::new(ByHeader { alex }))
        .with_backups(backups, restart)
        .with_moving_in(moving_in);
    Server { _dir: dir, _media: media, clock, jobs, api: api.into() }
}

impl Server {
    async fn send(&self, method: Method, uri: &str, who: &str, body: Option<Value>) -> Response {
        let mut request =
            Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-test-viewer", who);
        let body = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        let response = self.send(Method::GET, uri, "alex", None).await;
        (response.status(), json(response).await)
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains("tv-1") && !text.contains("srv-1"), "an answer held a Plex token: {text}");
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

fn plex(fake: &FakePlex) {
    fake.add_section("1", "movie", "Films", "/plex/media/Films");
    fake.add_title(FakeTitle {
        section: "1".into(),
        rating_key: "101".into(),
        kind: 1,
        title: "Arrival".into(),
        year: Some(2016),
        guids: vec!["tmdb://329865".into()],
        show: None,
        season: None,
        episode: None,
        file: Some(("/plex/media/Films/Arrival (2016)/Arrival (2016).mkv".into(), 7)),
        ..FakeTitle::default()
    });
    fake.watched("1", "101", FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_administrators_own_session_moves_in() {
    let fake = FakePlex::start().await;
    let s = server(&fake).await;
    let member = s.send(Method::GET, "/api/v1/moving-in/plex", "sam", None).await;
    assert_eq!(member.status(), StatusCode::FORBIDDEN);
    let request = Request::builder()
        .uri("/api/v1/moving-in/plex")
        .header("x-test-viewer", "alex")
        .header(header::AUTHORIZATION, "Bearer an-apps-token")
        .body(Body::empty())
        .unwrap();
    let token = s.api.router().oneshot(request).await.unwrap();
    assert_eq!(token.status(), StatusCode::FORBIDDEN, "never an app's token");
    let nobody = s.send(Method::GET, "/api/v1/moving-in/plex", "", None).await;
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);

    // Before signing in with Plex.
    let (status, body) = s.get("/api/v1/moving-in/plex/servers").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "plex_signed_out");
    let (status, body) = s.get("/api/v1/moving-in/plex").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["state"], "none");

    // A token Plex refuses.
    let refused =
        s.send(Method::POST, "/api/v1/moving-in/plex/sign-in", "alex", Some(json!({ "token": "not-a-token" }))).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(refused).await["code"], "plex_refused");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_runs_through_the_api_from_the_sign_in_to_the_report() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;

    let started = s.send(Method::POST, "/api/v1/moving-in/plex/sign-in", "alex", None).await;
    assert_eq!(started.status(), StatusCode::OK);
    let started = json(started).await;
    assert!(started["url"].as_str().unwrap().contains(started["code"].as_str().unwrap()));
    assert_eq!(s.get("/api/v1/moving-in/plex/sign-in").await.1["signed_in"], false);
    fake.allow();
    assert_eq!(s.get("/api/v1/moving-in/plex/sign-in").await.1["signed_in"], true);

    // A second tab of the same administrator has no access to the first
    // tab's sign-in, even after Plex accepts the first tab's PIN.
    let other = Request::builder()
        .uri("/api/v1/moving-in/plex/sign-in")
        .header("x-test-viewer", "alex")
        .header("x-bosh-plex-tab", Uuid::from_u128(1).to_string())
        .body(Body::empty())
        .unwrap();
    let answer = s.api.router().oneshot(other).await.unwrap();
    assert_eq!(json(answer).await["signed_in"], false);

    let (status, servers) = s.get("/api/v1/moving-in/plex/servers").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(servers.as_array().unwrap().len(), 1);
    let chosen = s.send(Method::POST, "/api/v1/moving-in/plex/server", "alex", Some(json!({ "id": MACHINE }))).await;
    assert_eq!(chosen.status(), StatusCode::OK);

    let mut plan = Value::Null;
    for _ in 0..200 {
        let (_, answer) = s.get("/api/v1/moving-in/plex/plan").await;
        if answer["ready"] == true {
            plan = answer["plan"].clone();
            break;
        }
        s.clock.advance(Duration::from_secs(1));
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(plan["libraries"][0]["title"], "Films", "{plan}");

    // Sam's PIN isn't given: Sam stays behind.
    let start = json!({ "people": [{ "plex_user": "3", "becomes": "leave_out" }] });
    let response = s.send(Method::POST, "/api/v1/moving-in/plex/start", "alex", Some(start.clone())).await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let mut state = Value::Null;
    for _ in 0..400 {
        state = s.get("/api/v1/moving-in/plex").await.1;
        if state["state"] == "finished" {
            break;
        }
        s.clock.advance(Duration::from_secs(31));
        s.jobs.wake();
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(state["state"], "finished", "{state}");
    assert_eq!(state["undo"]["kind"], "before_moving_in");
    assert_eq!(state["report"], true);

    let (status, report) = s.get("/api/v1/moving-in/plex/report").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(report["libraries"][0]["found"], 1, "{report}");

    // Home has no line once it's done.
    let (_, home) = s.get("/api/v1/home").await;
    assert!(home.get("moving_in").is_none(), "{home}");

    // Starting again needs a sign-in: the move forgot it as it ended.
    let again = s.send(Method::POST, "/api/v1/moving-in/plex/start", "alex", Some(json!({ "again": true }))).await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
    assert_eq!(json(again).await["code"], "plex_signed_out");

    // Stopping when nothing runs is fine.
    let stop = s.send(Method::DELETE, "/api/v1/moving-in/plex", "alex", None).await;
    assert_eq!(stop.status(), StatusCode::NO_CONTENT);
}
