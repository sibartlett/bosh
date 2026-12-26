//! Setting up and signing in, as the web client does.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::Served;

const PASSWORD: &str = "correct horse battery";

async fn api() -> (tempfile::TempDir, Served, Accounts) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let accounts = Accounts::new(context.clone(), db.clone());
    let connections = connections(&context, &db, &dir);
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
    (dir, api.into(), accounts)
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

/// A request as the web client sends it: JSON, with `X-Requested-With`.
async fn send(api: &Served, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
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
    api.router().oneshot(request.body(body).unwrap()).await.unwrap()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

/// The cookie to send back, from a `Set-Cookie`.
fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

async fn set_up(api: &Served, accounts: &Accounts) -> String {
    let code = accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = send(api, Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    cookie(&response)
}

#[tokio::test]
async fn setting_up_signs_the_owner_in() {
    let (_dir, api, accounts) = api().await;
    let state = json(send(&api, Method::GET, "/api/v1/auth/setup", None, None).await).await;
    assert_eq!(state["needed"], true);

    let wrong = send(
        &api,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "code": "nope", "name": "Sam", "password": PASSWORD })),
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);

    let code = accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = send(&api, Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap().to_owned();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("Path=/"), "{set}");
    let cookie = cookie(&response);
    let me = json(response).await;
    assert_eq!(me["profile"]["role"], "owner");
    assert_eq!(me["account"]["name"], "Sam");

    let me = json(send(&api, Method::GET, "/api/v1/me", Some(&cookie), None).await).await;
    assert_eq!(me["profile"]["name"], "Sam");
    assert_eq!(json(send(&api, Method::GET, "/api/v1/auth/setup", None, None).await).await["needed"], false);
}

#[tokio::test]
async fn signing_in_and_out() {
    let (_dir, api, accounts) = api().await;
    set_up(&api, &accounts).await;

    let wrong = send(
        &api,
        Method::POST,
        "/api/v1/auth/sign-in",
        None,
        Some(json!({ "name": "Sam", "password": "wrong password" })),
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let body = json(wrong).await;
    assert_eq!(body["code"], "unauthorized");
    assert!(!body.to_string().contains("wrong password"), "{body}");

    let response =
        send(&api, Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": "sam", "password": PASSWORD })))
            .await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie(&response);
    assert_eq!(send(&api, Method::GET, "/api/v1/me", Some(&cookie), None).await.status(), StatusCode::OK);

    let out = send(&api, Method::POST, "/api/v1/auth/sign-out", Some(&cookie), None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    assert!(out.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap().contains("Max-Age=0"));
    let after = send(&api, Method::GET, "/api/v1/me", Some(&cookie), None).await;
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED, "the session ended, not only the cookie");
}

#[tokio::test]
async fn too_many_failures_say_when_to_try_again() {
    let (_dir, api, accounts) = api().await;
    set_up(&api, &accounts).await;
    let attempt = || {
        send(&api, Method::POST, "/api/v1/auth/sign-in", None, Some(json!({ "name": "Sam", "password": "wrong one!" })))
    };
    for _ in 0..5 {
        assert_eq!(attempt().await.status(), StatusCode::UNAUTHORIZED);
    }
    let held = attempt().await;
    assert_eq!(held.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry: u64 = held.headers().get(header::RETRY_AFTER).unwrap().to_str().unwrap().parse().unwrap();
    assert!((1..=900).contains(&retry), "{retry}");
}

#[tokio::test]
async fn a_weak_password_names_the_field() {
    let (_dir, api, accounts) = api().await;
    let code = accounts.setup_code().await.unwrap().unwrap();
    let response = send(
        &api,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "code": code, "name": "Sam", "password": "password1" })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(body["code"], "invalid");
    assert!(body["details"]["fields"]["password"].is_string(), "{body}");
}

#[tokio::test]
async fn a_change_without_x_requested_with_is_refused() {
    let (_dir, api, accounts) = api().await;
    let cookie = set_up(&api, &accounts).await;
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/auth/sign-out")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let response = api.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(response).await["code"], "forbidden");
    assert_eq!(send(&api, Method::GET, "/api/v1/me", Some(&cookie), None).await.status(), StatusCode::OK, "still in");

    let read = Request::get("/api/v1/me").header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    assert_eq!(api.router().oneshot(read).await.unwrap().status(), StatusCode::OK, "reading needs no header");
}

#[tokio::test]
async fn a_made_up_cookie_opens_nothing() {
    let (_dir, api, accounts) = api().await;
    set_up(&api, &accounts).await;
    let made_up = format!("bosh_session={}", "ab".repeat(32));
    assert_eq!(send(&api, Method::GET, "/api/v1/me", Some(&made_up), None).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(send(&api, Method::GET, "/api/v1/me", None, None).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_session_a_restore_ended_says_so() {
    let (dir, api, accounts) = api().await;
    let cookie = set_up(&api, &accounts).await;
    // As a restore leaves it: the session gone, and noted as its doing.
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO ended_sessions SELECT token_hash, 'server_restored', created, last_used FROM sessions")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM sessions").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    for uri in ["/api/v1/me", "/api/v1/libraries"] {
        let after = send(&api, Method::GET, uri, Some(&cookie), None).await;
        assert_eq!(after.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(json(after).await["details"]["reason"], "server_restored", "{uri}");
    }
    let wrong = json!({ "name": "Sam", "password": "wrong password" });
    let wrong = json(send(&api, Method::POST, "/api/v1/auth/sign-in", Some(&cookie), Some(wrong)).await).await;
    assert_eq!(wrong["message"], "The sign-in name or password is wrong.", "other refusals stay as they are");
    assert!(wrong.get("details").is_none(), "{wrong}");
    let made_up = format!("bosh_session={}", "ab".repeat(32));
    let made_up = json(send(&api, Method::GET, "/api/v1/me", Some(&made_up), None).await).await;
    assert!(made_up.get("details").is_none(), "{made_up}");
}

#[tokio::test]
async fn the_libraries_need_a_session() {
    let (_dir, api, accounts) = api().await;
    let cookie = set_up(&api, &accounts).await;
    let list = send(&api, Method::GET, "/api/v1/libraries", Some(&cookie), None).await;
    assert_eq!(list.status(), StatusCode::OK);
    assert_eq!(json(list).await["items"], json!([]), "a new server has none");
    let anyone = send(&api, Method::GET, "/api/v1/libraries", None, None).await;
    assert_eq!(anyone.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_setup_code_is_checked_on_its_own() {
    let (_dir, api, accounts) = api().await;
    let check = |code: &str| send(&api, Method::POST, "/api/v1/auth/setup/code", None, Some(json!({ "code": code })));
    assert_eq!(check("AAAA-AAAA-AAAA").await.status(), StatusCode::FORBIDDEN);
    let code = accounts.setup_code().await.unwrap().unwrap();
    assert_eq!(check(&code.to_lowercase()).await.status(), StatusCode::NO_CONTENT);
    // Not used up: it still sets up, and nothing was made.
    assert_eq!(json(send(&api, Method::GET, "/api/v1/auth/setup", None, None).await).await["needed"], true);
    let bad = send(&api, Method::POST, "/api/v1/auth/setup/code", None, Some(json!({ "nope": 1 }))).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    set_up(&api, &accounts).await;
    assert_eq!(check(&code).await.status(), StatusCode::CONFLICT);
    // Wrong codes count as setting up's do.
    let (_dir, api, _) = self::api().await;
    for _ in 0..5 {
        let wrong =
            send(&api, Method::POST, "/api/v1/auth/setup/code", None, Some(json!({ "code": "AAAA-AAAA-AAAA" })));
        assert_eq!(wrong.await.status(), StatusCode::FORBIDDEN);
    }
    let held = send(&api, Method::POST, "/api/v1/auth/setup/code", None, Some(json!({ "code": "AAAA-AAAA-AAAA" })));
    assert_eq!(held.await.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn setups_progress_is_kept_on_the_server() {
    let (_dir, api, accounts) = api().await;
    assert_eq!(send(&api, Method::GET, "/api/v1/server/setup", None, None).await.status(), StatusCode::UNAUTHORIZED);
    let cookie = set_up(&api, &accounts).await;
    let fresh = json(send(&api, Method::GET, "/api/v1/server/setup", Some(&cookie), None).await).await;
    assert_eq!(fresh["at"], "server");
    assert_eq!(fresh["done"], json!([]));
    assert_eq!(fresh["finished"], false);
    assert!(fresh["docker"].is_boolean());

    let changed = ["server", "libraries", "playback"];
    let sent = json!({ "at": "playback", "changed": changed, "done": ["libraries", "server"], "skipped": ["server", "playback"], "finished": false });
    let kept = send(&api, Method::PUT, "/api/v1/server/setup", Some(&cookie), Some(sent)).await;
    assert_eq!(kept.status(), StatusCode::OK);
    let kept = json(kept).await;
    assert_eq!(kept["done"], json!(["server", "libraries"]), "in order");
    assert_eq!(kept["skipped"], json!(["playback"]), "done wins");
    let read = json(send(&api, Method::GET, "/api/v1/server/setup", Some(&cookie), None).await).await;
    assert_eq!(read, kept);

    let wrong = json!({ "at": "playback", "changed": [], "done": ["nowhere"], "skipped": [], "finished": true });
    let wrong = send(&api, Method::PUT, "/api/v1/server/setup", Some(&cookie), Some(wrong)).await;
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(json(wrong).await["details"]["fields"]["done"].is_string());
}

#[tokio::test]
async fn two_setup_pages_keep_each_others_steps() {
    let (_dir, api, accounts) = api().await;
    let cookie = set_up(&api, &accounts).await;
    let put = |body| send(&api, Method::PUT, "/api/v1/server/setup", Some(&cookie), Some(body));
    let first = json!({"at":"start","changed":["server"],"done":["server"],"skipped":[],"finished":false});
    assert_eq!(put(first).await.status(), StatusCode::OK);
    let second = json!({"at":"playback","changed":["libraries"],"done":[],"skipped":["libraries"],"finished":false});
    let kept = json(put(second).await).await;
    assert_eq!(kept["done"], json!(["server"]));
    assert_eq!(kept["skipped"], json!(["libraries"]));
    let revisit = json!({"at":"start","changed":["libraries"],"done":["libraries"],"skipped":[],"finished":false});
    let kept = json(put(revisit).await).await;
    assert_eq!(kept["done"], json!(["server", "libraries"]));
    assert_eq!(kept["skipped"], json!([]));
    let choose = json!({"at":"plex","changed":["start","libraries","plex"],"done":["start"],"skipped":["libraries"],"finished":false});
    assert_eq!(put(choose).await.status(), StatusCode::OK);
    let stale = json!({"at":"playback","changed":["libraries"],"done":["libraries"],"skipped":[],"finished":false});
    let kept = json(put(stale).await).await;
    assert_eq!(kept["done"], json!(["server", "start"]));
    assert_eq!(kept["skipped"], json!(["libraries"]));
    let bad = json!({"at":"start","changed":["unknown"],"done":[],"skipped":[],"finished":false});
    assert_eq!(put(bad).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn setup_once_finished_stays_finished() {
    let (_dir, api, accounts) = api().await;
    let cookie = set_up(&api, &accounts).await;
    let finished =
        json!({ "at": "playback", "changed": ["server"], "done": ["server"], "skipped": [], "finished": true });
    assert_eq!(
        send(&api, Method::PUT, "/api/v1/server/setup", Some(&cookie), Some(finished)).await.status(),
        StatusCode::OK
    );
    // A page that didn't know.
    let stale =
        json!({ "at": "libraries", "changed": ["libraries"], "done": [], "skipped": ["libraries"], "finished": false });
    let kept = json(send(&api, Method::PUT, "/api/v1/server/setup", Some(&cookie), Some(stale)).await).await;
    assert_eq!(kept["finished"], true);
    assert_eq!(kept["at"], "playback");
    assert_eq!(kept["done"], json!(["server"]));
    assert_eq!(kept["skipped"], json!([]));
}
