//! The API's routes as a client sees them.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use api::{Api, Audience, Auth, Event, EventType, NoAccounts, Viewer};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

struct Signed(Viewer);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(Some(self.0)))
    }
}

const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };

async fn api_with(auth: Arc<dyn Auth>) -> (tempfile::TempDir, Served) {
    api_on(auth, jobs::CpuPool::for_this_computer()).await
}

/// The API with its processor work on `cpu`.
async fn api_on(auth: Arc<dyn Auth>, cpu: jobs::CpuPool) -> (tempfile::TempDir, Served) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let connections = connections(&context, &db, &dir);
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).cpu(cpu).build();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    (dir, Api::new(context, db, accounts, catalog, connections, jobs, auth).into())
}

/// The server's connections, with this computer's integration.
fn connections(context: &Context, db: &db::Db, dir: &tempfile::TempDir) -> integrations::Connections {
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    )
}

async fn api() -> (tempfile::TempDir, Served) {
    api_with(Arc::new(NoAccounts)).await
}

async fn call(api: &Served, method: Method, uri: &str) -> Response {
    let request = Request::builder().method(method).uri(uri).body(Body::empty()).unwrap();
    api.router().oneshot(request).await.unwrap()
}

async fn get(api: &Served, uri: &str) -> Response {
    call(api, Method::GET, uri).await
}

async fn json(response: Response) -> serde_json::Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

/// The stream's next chunk, or None when it ends (5 s at most).
async fn chunk(body: &mut Body) -> Option<String> {
    let frame = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.unwrap()?.unwrap();
    Some(String::from_utf8(frame.into_data().unwrap_or_else(|_| Bytes::new()).to_vec()).unwrap())
}

#[tokio::test]
async fn health_follows_the_server() {
    let (_dir, api) = api().await;
    assert_eq!(get(&api, "/health/live").await.status(), StatusCode::OK);
    assert_eq!(get(&api, "/health/ready").await.status(), StatusCode::OK);

    api.stop();
    assert_eq!(get(&api, "/health/live").await.status(), StatusCode::OK, "the process still runs");
    assert_eq!(get(&api, "/health/ready").await.status(), StatusCode::SERVICE_UNAVAILABLE);
    let stopping = get(&api, "/api/v1/server").await;
    assert_eq!(stopping.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json(stopping).await["code"], "unavailable");
}

#[tokio::test]
async fn the_server_says_what_it_is_with_every_answers_headers() {
    let (_dir, api) = api().await;
    let response = get(&api, "/api/v1/server").await;
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers().clone();
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
        ("cross-origin-opener-policy", "same-origin"),
        ("x-robots-tag", "noindex, nofollow"),
        ("cache-control", "no-store"),
    ] {
        assert_eq!(headers.get(name).unwrap(), value, "{name}");
    }
    let id = headers.get("x-request-id").unwrap().to_str().unwrap();
    assert_eq!(Uuid::parse_str(id).unwrap().get_version_num(), 7);

    let body = json(response).await;
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["api_versions"], serde_json::json!(["v1"]));
    assert!(body.get("commit").is_none(), "a build that didn't know its commit leaves it out");
    let body = json(get(&api.with(|api| api.with_commit(Some("0123abcde"))), "/api/v1/server").await).await;
    assert_eq!(body["commit"], "0123abcde", "as public as the version");
}

/// A page of a library whose answer is large (over 128 KiB): its address.
async fn large_library(dir: &tempfile::TempDir) -> String {
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(4)));
    let catalog = catalog::Catalog::new(context, db.clone());
    let added = catalog
        .add_library(catalog::NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![catalog::NewLocation { connection: Uuid::from_u128(1), root: "/movies".into() }],
        })
        .await
        .unwrap();
    for n in 0..50_u8 {
        let file = catalog::FileFacts {
            path: format!("/{n}.mkv"),
            size: i64::from(n),
            modified: None,
            version: None,
            fingerprint: Some(vec![n]),
        };
        let guess = catalog::Guess {
            kind: "movie",
            title: format!("{n} {}", "long ".repeat(700)),
            year: Some(1950 + i32::from(n)),
            ids: vec![],
            edition: None,
            episode: None,
        };
        let part = catalog::NewPart { file, position: 0 };
        catalog.add_copy(added.locations[0].id, vec![part], &guess).await.unwrap();
    }
    db.close().await;
    format!("/api/v1/libraries/{}/works?limit=50", added.library.id)
}

/// Browsing's large answers don't wait for the processor pool, which a
/// scan's pictures can hold for minutes.
#[tokio::test]
async fn a_large_answer_is_gzipped_while_the_processor_pool_is_busy() {
    let cpu = jobs::CpuPool::new(1);
    let (dir, api) = api_on(Arc::new(Signed(SAM)), cpu.clone()).await;
    let library = large_library(&dir).await;
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (begins, begun) = tokio::sync::oneshot::channel();
    let busy = tokio::spawn(async move {
        cpu.run(move || {
            let _ = begins.send(());
            held.recv()
        })
        .await
    });
    begun.await.unwrap();
    for uri in [&library, "/api/v1/openapi.json"] {
        let request = Request::builder().uri(uri).header("accept-encoding", "gzip");
        let answer = api.router().oneshot(request.body(Body::empty()).unwrap());
        let answer = tokio::time::timeout(Duration::from_secs(20), answer).await.expect("it waited behind the pool");
        assert_eq!(answer.unwrap().headers()["content-encoding"], "gzip", "{uri}");
    }
    drop(release);
    let _ = busy.await.unwrap();
}

#[tokio::test]
async fn browsings_larger_answers_are_gzipped_when_asked() {
    let (dir, api) = api_with(Arc::new(Signed(SAM))).await;
    let library = large_library(&dir).await;
    let send = |uri: &str, coding: Option<&str>| {
        let mut request = Request::builder().uri(uri);
        if let Some(coding) = coding {
            request = request.header("accept-encoding", coding);
        }
        api.router().oneshot(request.body(Body::empty()).unwrap())
    };
    // The document is compressed once and kept, apart from the others.
    for uri in [&library, "/api/v1/openapi.json", "/api/v1/openapi.json"] {
        let plain = send(uri, None).await.unwrap();
        assert!(plain.headers().get("content-encoding").is_none());
        assert_eq!(plain.headers()["vary"], "accept-encoding", "{uri}");
        let plain = plain.into_body().collect().await.unwrap().to_bytes();
        assert!(plain.len() > 128 * 1024, "{uri} is large: gzipped off the async threads");

        let zipped = send(uri, Some("gzip, deflate, br")).await.unwrap();
        assert_eq!(zipped.status(), StatusCode::OK);
        assert_eq!(zipped.headers()["content-encoding"], "gzip", "{uri}");
        assert_eq!(zipped.headers()["cache-control"], "no-store", "headers stay");
        let zipped = zipped.into_body().collect().await.unwrap().to_bytes();
        assert!(zipped.len() < plain.len() / 3, "{} of {}", zipped.len(), plain.len());
        let mut back = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&zipped[..]), &mut back).unwrap();
        assert_eq!(back, plain);
    }

    // Not a browsing route: as it is.
    let other = send("/api/v1/server", Some("gzip")).await.unwrap();
    assert!(other.headers().get("content-encoding").is_none());
}

#[tokio::test]
async fn what_isnt_there_answers_in_the_error_shape() {
    let (_dir, api) = api().await;
    let missing = get(&api, "/api/v1/no-such-route").await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let body = json(missing).await;
    assert_eq!(body["code"], "not_found");
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));

    let wrong_method = call(&api, Method::POST, "/api/v1/server").await;
    assert_eq!(wrong_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(json(wrong_method).await["code"], "method_not_allowed");

    let outside_method = call(&api, Method::POST, "/health/live").await;
    assert_eq!(outside_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert!(outside_method.headers().get("content-type").is_none(), "outside the API, no JSON");

    // Other addresses are the web client's; a file it hasn't is missing.
    let outside = get(&api, "/no-such-file.js").await;
    assert_eq!(outside.status(), StatusCode::NOT_FOUND);
    assert_eq!(outside.headers().get("x-frame-options").unwrap(), "DENY", "headers go on every answer");
    assert_eq!(outside.headers().get("x-robots-tag").unwrap(), "noindex, nofollow");
    let robots = get(&api, "/robots.txt").await;
    assert_eq!(robots.status(), StatusCode::OK, "the server's own, built client or not");
    assert_eq!(robots.headers().get("x-robots-tag").unwrap(), "noindex, nofollow");
}

#[tokio::test]
async fn errors_are_written_in_a_language_the_server_has() {
    let (_dir, api) = api().await;
    // English is the only language until version 1: a device asking for
    // others, or for none, falls back to the server's language, then
    // English.
    for asked in [Some("fr-CA, de;q=0.5"), Some("en-GB"), None] {
        let mut request = Request::builder().uri("/api/v1/no-such-route");
        if let Some(asked) = asked {
            request = request.header("accept-language", asked);
        }
        let answer = api.router().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(answer.status(), StatusCode::NOT_FOUND);
        assert!(answer.headers().get("content-length").is_none_or(|l| l != "0"));
        let body = json(answer).await;
        assert_eq!(body["message"], "There's nothing here.", "asking for {asked:?}");
    }
}

#[tokio::test]
async fn events_need_a_sign_in() {
    let (_dir, api) = api().await;
    let response = get(&api, "/api/v1/events").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json(response).await["code"], "unauthorized");
    let response = get(&api, "/api/v1/events?after=abc").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "who's asking comes before the query");
}

#[tokio::test]
async fn a_bad_after_answers_in_the_error_shape() {
    let (_dir, api) = api_with(Arc::new(Signed(SAM))).await;
    let response = get(&api, "/api/v1/events?after=abc").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json(response).await["code"], "bad_request");
}

#[tokio::test]
async fn an_unreadable_last_event_id_is_told_to_reset() {
    let (_dir, api) = api_with(Arc::new(Signed(SAM))).await;
    let request = Request::get("/api/v1/events").header("last-event-id", "yesterday").body(Body::empty()).unwrap();
    let mut body = api.router().oneshot(request).await.unwrap().into_body();
    let sent = chunk(&mut body).await.unwrap();
    assert!(sent.contains("event: reset\n"), "{sent}");
}

#[tokio::test]
async fn events_stream_until_the_server_stops() {
    let (_dir, api) = api_with(Arc::new(Signed(SAM))).await;
    let response = get(&api, "/api/v1/events").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get("content-type").unwrap(), "text/event-stream");
    assert_eq!(response.headers().get("x-accel-buffering").unwrap(), "no");
    let mut body = response.into_body();

    let seq =
        api.hub().publish(Event::new(EventType::ServerStopping, Audience::Profile(SAM.profile), Default::default()));
    let sent = chunk(&mut body).await.unwrap();
    assert!(sent.contains(&format!("id: {seq}\n")) && sent.contains(&format!("\"seq\":{seq}")), "{sent}");

    api.stop();
    let sent = chunk(&mut body).await.unwrap();
    assert!(sent.contains("event: server_stopping\n"), "{sent}");
    assert_eq!(chunk(&mut body).await, None, "the stream ends");

    // A client that comes back with the last id gets nothing missed.
    let again = api.hub().latest();
    let request =
        Request::get("/api/v1/events").header("last-event-id", again.to_string()).body(Body::empty()).unwrap();
    let response = api.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "not while the server stops");
}

#[tokio::test]
async fn a_client_back_from_far_away_is_told_to_reset() {
    let (_dir, api) = api_with(Arc::new(Signed(SAM))).await;
    let latest = api.hub().latest();
    let mut body = get(&api, "/api/v1/events?after=12").await.into_body();
    let sent = chunk(&mut body).await.unwrap();
    assert!(sent.contains("event: reset\n") && sent.contains(&format!("id: {latest}\n")), "{sent}");
}

#[tokio::test]
async fn the_served_document_is_the_committed_one() {
    let (_dir, api) = api().await;
    let served = get(&api, "/api/v1/openapi.json").await;
    assert_eq!(served.headers().get("content-type").unwrap(), "application/json");
    let served = served.into_body().collect().await.unwrap().to_bytes();
    let generated = api::openapi_json();
    assert_eq!(served, generated.as_bytes());

    let committed = concat!(env!("CARGO_MANIFEST_DIR"), "/openapi.json");
    if std::env::var_os("BOSH_WRITE_OPENAPI").is_some() {
        std::fs::write(committed, &generated).unwrap();
    }
    let on_disk = std::fs::read_to_string(committed).unwrap_or_default();
    assert!(
        on_disk == generated,
        "crates/api/openapi.json is out of date: run `BOSH_WRITE_OPENAPI=1 cargo nextest run -p api the_served_document_is_the_committed_one` and commit it"
    );
}

#[tokio::test]
async fn every_route_says_who_may_call_it() {
    let document: serde_json::Value = serde_json::from_str(&api::openapi_json()).unwrap();
    let paths = document["paths"].as_object().unwrap();
    assert!(paths.contains_key("/api/v1/events") && paths.contains_key("/health/ready"), "{paths:?}");
    for (path, operations) in paths {
        for (method, operation) in operations.as_object().unwrap() {
            let access = operation["x-access"].as_str();
            assert!(access.is_some(), "{method} {path} has no x-access");
        }
    }
}
