//! A Schedules Direct connection's screens, with a local stand-in for the
//! service.

#![cfg(feature = "schedulesdirect")]
#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use schedulesdirect::fake::FakeSchedulesDirect;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "correct horse";
/// 2026-11-27T12:00:00Z.
const NOW: u64 = 1_795_780_800;

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    fake: FakeSchedulesDirect,
    api: Api,
    jobs: jobs::Jobs,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

async fn server(viewer: Option<Viewer>) -> Server {
    server_with(viewer, false).await
}

/// The server, with Live TV when `with_live`.
async fn server_with(viewer: Option<Viewer>, with_live: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(NOW)), Arc::new(SeededRandom::new(3)));
    let fake = FakeSchedulesDirect::start("simon", PASSWORD, NOW as i64).await;
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(schedulesdirect::SchedulesDirect::at(context.clone(), fake.api()))).unwrap();
    let connections = integrations::Connections::new(
        Context::system(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let live = with_live.then(|| live::Live::with(context.clone(), db.clone(), connections.clone(), None, Vec::new()));
    let api = Api::new(context, db, accounts, catalog, connections, jobs.clone(), Arc::new(Signed(viewer)));
    let api = match live {
        Some(live) => api.with_live(live),
        None => api,
    };
    Server { _dir: dir, fake, api, jobs }
}

impl Server {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn add(&self) -> (String, Value) {
        let settings = json!({ "username": "simon", "password": PASSWORD });
        let added = self
            .send(
                Method::POST,
                "/api/v1/connections",
                Some(json!({ "integration": "schedulesdirect", "settings": settings })),
            )
            .await;
        assert_eq!(added.status(), StatusCode::CREATED);
        let added = json(added).await;
        (added["connection"]["id"].as_str().unwrap().to_owned(), added)
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn an_administrator_signs_in_chooses_a_lineup_and_sees_its_stations() {
    let s = server(Some(OWNER)).await;
    let (id, added) = s.add().await;
    assert_eq!(added["connection"]["roles"], json!(["guide_source"]));
    assert_eq!(added["connection"]["secrets_set"], json!(["password", "username"]));
    assert_eq!(added["connection"]["secret_endings"], json!({}), "neither is shown, even in part");
    assert_eq!(added["facts"][0], json!({ "key": "schedulesdirect.lineups", "values": { "count": "0" } }));
    assert!(!added.to_string().contains(PASSWORD));
    let base = format!("/api/v1/connections/{id}/schedules-direct");

    let account = json(s.send(Method::GET, &base, None).await).await;
    assert_eq!(account, json!({ "expires": "2027-03-01", "lapsed": false, "max_lineups": 4, "lineups": [] }));

    let countries = json(s.send(Method::GET, &format!("{base}/countries"), None).await).await;
    assert!(countries["items"].as_array().unwrap().iter().any(|c| c["code"] == "USA"));

    let found = s.send(Method::GET, &format!("{base}/headends?country=USA&postal_code=60030"), None).await;
    assert_eq!(found.status(), StatusCode::OK);
    let found = json(found).await;
    assert!(found["items"].as_array().unwrap().iter().any(|h| h["lineups"][0]["id"] == "USA-OTA-60030"));
    let missing = s.send(Method::GET, &format!("{base}/headends?country=USA"), None).await;
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let refused = s.send(Method::GET, &format!("{base}/headends?country=usa&postal_code=60030"), None).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(refused).await["details"]["reason"], "schedulesdirect.no_such_country");

    let added = s.send(Method::PUT, &format!("{base}/lineups/USA-OTA-60030"), None).await;
    assert_eq!(added.status(), StatusCode::OK);
    assert_eq!(json(added).await, json!({ "changes_remaining": 5 }));
    let jobs = s.jobs.list(50).await.unwrap();
    assert!(!jobs.iter().any(|j| j.kind == live::GUIDE), "no guide read where there's no Live TV: {jobs:?}");
    let account = json(s.send(Method::GET, &base, None).await).await;
    assert_eq!(account["lineups"][0]["id"], "USA-OTA-60030");
    assert_eq!(account["lineups"][0]["transport"], "Antenna");

    let stations = json(s.send(Method::GET, &format!("{base}/stations"), None).await).await;
    let wls = stations["items"].as_array().unwrap().iter().find(|s| s["id"] == "19651").unwrap().clone();
    assert_eq!(wls["call_sign"], "WLSDT");
    assert_eq!(wls["numbers"], json!(["7.1"]));
    assert_eq!(wls["affiliate"], "ABC");

    s.fake.set_max_lineups(1);
    let full = s.send(Method::PUT, &format!("{base}/lineups/USA-IL57303-X"), None).await;
    assert_eq!(full.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(full).await["details"]["reason"], "schedulesdirect.lineups_full");

    let removed = s.send(Method::DELETE, &format!("{base}/lineups/USA-OTA-60030"), None).await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert!(s.fake.lineups().is_empty());

    s.fake.set_busy(true);
    let busy = s.send(Method::GET, &format!("{base}/countries"), None).await;
    assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json(busy).await["details"]["reason"], "schedulesdirect.busy");
}

#[tokio::test]
async fn only_administrators_and_only_schedules_direct_connections() {
    let s = server(Some(OWNER)).await;
    let (id, _) = s.add().await;
    let other = Uuid::from_u128(99);
    let none = s.send(Method::GET, &format!("/api/v1/connections/{other}/schedules-direct"), None).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
    let member = server(Some(MEMBER)).await;
    let refused = member.send(Method::GET, &format!("/api/v1/connections/{id}/schedules-direct/countries"), None).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_guide_added_is_live_tvs_at_once() {
    let s = server_with(Some(OWNER), true).await;
    let (id, _) = s.add().await;
    // Listed in Settings → Live TV's Guides as soon as it's added, not at
    // the next due check.
    let guides = s.send(Method::GET, "/api/v1/live/guides", None).await;
    assert_eq!(guides.status(), StatusCode::OK);
    let guides = json(guides).await;
    assert_eq!(guides["items"].as_array().unwrap().len(), 1, "{guides}");
    assert_eq!(guides["items"][0]["id"], id.as_str());
    assert_eq!(guides["items"][0]["integration"], "schedulesdirect");
}

#[tokio::test]
async fn a_lineup_added_or_taken_off_has_the_guide_read_again() {
    let s = server_with(Some(OWNER), true).await;
    let (id, _) = s.add().await;
    let base = format!("/api/v1/connections/{id}/schedules-direct");
    let reads = || async {
        let jobs = s.jobs.list(50).await.unwrap();
        jobs.into_iter().filter(|j| j.kind == live::GUIDE && j.subject == id).collect::<Vec<_>>()
    };
    // The read on adding, before any lineup, is done with.
    for job in reads().await {
        s.jobs.cancel(job.id).await.unwrap();
    }
    assert!(reads().await.is_empty());
    let added = s.send(Method::PUT, &format!("{base}/lineups/USA-OTA-60030"), None).await;
    assert_eq!(added.status(), StatusCode::OK);
    assert_eq!(reads().await.len(), 1, "the new lineup's stations are read now");
    for job in reads().await {
        s.jobs.cancel(job.id).await.unwrap();
    }
    let removed = s.send(Method::DELETE, &format!("{base}/lineups/USA-OTA-60030"), None).await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(reads().await.len(), 1, "and read again when one goes");
}
