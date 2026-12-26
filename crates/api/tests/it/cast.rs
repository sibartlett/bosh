//! Casting through the API: who may cast (the profiles of the owner's
//! account and of those marked home), a server only its own computer
//! reaches, and Settings → Network for administrators. Casts to fake
//! devices are the `cast` crate's own tests.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

/// The owner, an administrator.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// A member's profile of the owner's account: the household.
const CHILD: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(3), admin: false };
/// A friend's account elsewhere.
const FRIEND: Viewer = Viewer { account: Uuid::from_u128(4), profile: Uuid::from_u128(5), admin: false };
/// Another account, marked home.
const HOME: Viewer = Viewer { account: Uuid::from_u128(6), profile: Uuid::from_u128(7), admin: false };
/// One marked home that's disabled.
const GONE: Viewer = Viewer { account: Uuid::from_u128(8), profile: Uuid::from_u128(10), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    api: Served,
}

/// Casting that finds no device.
pub(crate) fn casting(
    context: &Context,
    db: &db::Db,
    catalog: &catalog::Catalog,
    playback: &playback::Playback,
) -> cast::Casting {
    let options = cast::Options {
        listening: cast::Listening { address: "127.0.0.1:8096".parse().unwrap(), loopback: false },
        setup_port: 9,
        look: Box::new(cast::Mdns),
        docker_bridge: true,
        cast_within: cast::CAST_WITHIN,
        sees: None,
        seer: None,
        live_rules: None,
    };
    cast::Casting::new(context.clone(), db.clone(), catalog.clone(), playback.clone(), &[3; 32], options)
}

/// A server listening on its own computer only, casting or not.
async fn server(viewer: Option<Viewer>, casting: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let mut tx = db.write().await.unwrap();
    for (account, name, home, disabled) in [
        (OWNER.account, "owner", 0, 0),
        (FRIEND.account, "friend", 0, 0),
        (HOME.account, "home", 1, 0),
        (GONE.account, "gone", 1, 1),
    ] {
        sqlx::query("INSERT INTO accounts (id, name, home, disabled, created) VALUES (?1, ?2, ?3, ?4, 0)")
            .bind(account)
            .bind(name)
            .bind(home)
            .bind(disabled)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, role, main) in [(OWNER, 1, 1), (CHILD, 3, 0), (FRIEND, 3, 1), (HOME, 3, 1), (GONE, 3, 1)] {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'p', ?3, ?4, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(role)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let mut api =
        Api::new(context.clone(), db.clone(), accounts, catalog.clone(), connections, jobs, Arc::new(Signed(viewer)));
    if casting {
        let casting = self::casting(&context, &db, &catalog, &playback);
        casting.load().await.unwrap();
        api = api.with_casting(casting);
    }
    Server { _dir: dir, api: api.into() }
}

impl Server {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("x-requested-with", "web");
        let request = request.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let response = self.api.router().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

fn a_cast() -> Value {
    json!({ "device": "cast:tv", "work": Uuid::from_u128(9) })
}

#[tokio::test]
async fn home_accounts_profiles_see_devices_and_others_dont() {
    for viewer in [CHILD, HOME] {
        let household = server(Some(viewer), true).await;
        let (status, body) = household.send(Method::GET, "/api/v1/cast/devices", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], json!({ "casting": false, "reachable": false, "docker_bridge": true }));
        assert_eq!(body["devices"], json!([]));
        for (method, uri, body) in cast_routes() {
            let (status, answer) = household.send(method, uri, body).await;
            assert_ne!(status, StatusCode::FORBIDDEN, "{uri}: {answer}");
        }
    }
    for viewer in [FRIEND, GONE] {
        let elsewhere = server(Some(viewer), true).await;
        for (method, uri, body) in cast_routes() {
            let (status, answer) = elsewhere.send(method, uri, body).await;
            assert_eq!((status, answer["code"].as_str()), (StatusCode::FORBIDDEN, Some("forbidden")), "{uri}");
        }
    }
    // Home is a permission to cast, not to change casting's settings.
    let home = server(Some(HOME), true).await;
    for (method, uri, body) in [
        (Method::GET, "/api/v1/network/settings", None),
        (Method::PATCH, "/api/v1/network/settings", Some(json!({ "casting": true }))),
        (Method::GET, "/api/v1/network/devices", None),
        (Method::GET, "/api/v1/network/airplay-pairings", None),
    ] {
        assert_eq!(home.send(method, uri, body).await.0, StatusCode::FORBIDDEN, "{uri}");
    }
    let nobody = server(None, true).await;
    assert_eq!(nobody.send(Method::GET, "/api/v1/cast/devices", None).await.0, StatusCode::UNAUTHORIZED);
}

/// Every route casting has.
fn cast_routes() -> [(Method, &'static str, Option<Value>); 7] {
    [
        (Method::GET, "/api/v1/cast/devices", None),
        (Method::POST, "/api/v1/cast", Some(a_cast())),
        (Method::DELETE, "/api/v1/cast/01980000-0000-7000-8000-000000000001", None),
        (Method::POST, "/api/v1/cast/devices/airplay:den/pin", None),
        (Method::POST, "/api/v1/cast/devices/airplay:den/pairing", Some(json!({ "pin": "1234" }))),
        (Method::POST, "/api/v1/cast/channel", Some(a_channel_cast())),
        (Method::POST, "/api/v1/cast/channel/step", Some(json!({ "device": "cast:tv", "direction": "next" }))),
    ]
}

fn a_channel_cast() -> Value {
    json!({ "device": "cast:tv", "channel": Uuid::from_u128(9) })
}

#[tokio::test]
async fn a_channel_casts_only_where_the_server_has_live_tv() {
    // Casting channels needs Live TV's tuning (casting.md#live-tv); the
    // casts themselves are the `cast` crate's tests.
    let child = server(Some(CHILD), true).await;
    let (status, body) = child.send(Method::POST, "/api/v1/cast/channel", Some(a_channel_cast())).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("unavailable")), "{body}");
    let step = json!({ "device": "cast:tv", "direction": "next" });
    let (status, body) = child.send(Method::POST, "/api/v1/cast/channel/step", Some(step)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
}

#[tokio::test]
async fn a_cast_given_up_first_never_starts() {
    let child = server(Some(CHILD), true).await;
    let id = Uuid::from_u128(77);
    let given_up = format!("/api/v1/cast/{id}");
    assert_eq!(child.send(Method::DELETE, &given_up, None).await.0, StatusCode::NO_CONTENT);
    let named = json!({ "id": id, "device": "cast:tv", "work": Uuid::from_u128(9) });
    let (status, body) = child.send(Method::POST, "/api/v1/cast", Some(named)).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("cast_failed")), "{body}");
    assert_eq!(body["details"]["reason"], "stopped");
    // Another goes as far as it did.
    let (_, body) = child.send(Method::POST, "/api/v1/cast", Some(a_cast())).await;
    assert_eq!(body["code"], "cast_unreachable");
    assert_eq!(child.send(Method::DELETE, "/api/v1/cast/tv", None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_server_only_its_own_computer_reaches_answers_cast_unreachable() {
    let child = server(Some(CHILD), true).await;
    let (status, body) = child.send(Method::POST, "/api/v1/cast", Some(a_cast())).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("cast_unreachable")));
    let (status, _) = child.send(Method::POST, "/api/v1/cast", Some(json!({ "device": 3 }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn without_casting_the_routes_answer_unavailable() {
    let child = server(Some(CHILD), false).await;
    let (status, body) = child.send(Method::GET, "/api/v1/cast/devices", None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("unavailable")));
    let (status, _) = child.send(Method::GET, "/api/v1/cast/streams/key/subtitled.m3u8", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn administrators_turn_casting_on_and_keep_devices_and_pairings() {
    let child = server(Some(CHILD), true).await;
    assert_eq!(child.send(Method::GET, "/api/v1/network/settings", None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(child.send(Method::GET, "/api/v1/network/airplay-pairings", None).await.0, StatusCode::FORBIDDEN);

    let owner = server(Some(OWNER), true).await;
    let (status, body) = owner.send(Method::GET, "/api/v1/network/settings", None).await;
    assert_eq!((status, body["casting"].clone()), (StatusCode::OK, json!(false)));
    let (status, body) = owner.send(Method::PATCH, "/api/v1/network/settings", Some(json!({ "casting": true }))).await;
    assert_eq!((status, body["casting"].clone()), (StatusCode::OK, json!(true)));
    let (status, body) = owner.send(Method::GET, "/api/v1/network/airplay-pairings", None).await;
    assert_eq!((status, body), (StatusCode::OK, json!([])));
    let (status, body) = owner.send(Method::GET, "/api/v1/network/devices", None).await;
    assert_eq!((status, body), (StatusCode::OK, json!([])));
    let (status, body) =
        owner.send(Method::POST, "/api/v1/network/devices", Some(json!({ "address": "8.8.8.8" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("invalid")));
    let gone = format!("/api/v1/network/devices/{}", Uuid::from_u128(7));
    assert_eq!(owner.send(Method::DELETE, &gone, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(owner.send(Method::DELETE, "/api/v1/network/airplay-pairings/den", None).await.0, StatusCode::NOT_FOUND);
}
