//! Activity's numbers and History through the API: who may read them,
//! whose plays each administrator sees, and how long plays are kept.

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
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const NOW_MS: i64 = 1_795_000_000_000;

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    api: Api,
    accounts: Accounts,
    machine: playback::Machine,
    clock: Arc<ManualClock>,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let accounts = Accounts::new(context.clone(), db.clone());
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let machine = playback::Machine::new(playback.clone(), dir.path().to_path_buf());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context,
        db.clone(),
        accounts.clone(),
        catalog,
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_playback(playback)
    .with_machine(machine.clone());
    Server { _dir: dir, db, api, accounts, machine, clock }
}

async fn send(s: &Server, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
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
    s.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

async fn call(s: &Server, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
    let response = send(s, method, uri, cookie, body).await;
    (response.status(), json(response).await)
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

/// Sam, the owner: their cookie and profile.
async fn owner(s: &Server) -> (String, Uuid) {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie(&response);
    let me = json(response).await;
    (cookie, me["profile"]["id"].as_str().unwrap().parse().unwrap())
}

/// Someone joining by an invitation of `by`'s: their cookie and profile.
async fn join(s: &Server, by: &str, name: &str, role: &str) -> (String, Uuid) {
    let (status, made) =
        call(s, Method::POST, "/api/v1/invitations", Some(by), Some(json!({ "role": role, "note": name }))).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let body = json!({ "code": made["code"], "name": name, "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie(&response);
    let me = json(response).await;
    (cookie, me["profile"]["id"].as_str().unwrap().parse().unwrap())
}

/// A movie, and a play of it by `profile` ended `days_ago`.
async fn play(s: &Server, profile: Uuid, days_ago: i64, device: &str) {
    let work = Uuid::from_u128(77);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Heat', 'heat', 'provider', 1)",
    )
    .bind(work)
    .execute(&mut *tx)
    .await
    .unwrap();
    let at = NOW_MS - days_ago * 86_400_000;
    sqlx::query(
        "INSERT INTO history (id, profile_id, work_id, device, device_kind, app, started, played, position, duration,
                              ended, updated, method)
         VALUES (?1, ?2, ?3, ?4, 'jellyfin', 'Swiftfin', ?5, 3000000, 3300000, 3600000, ?6, ?6, 'transcode')",
    )
    .bind(Uuid::from_u128(1000 + u128::try_from(days_ago).unwrap()))
    .bind(profile)
    .bind(work)
    .bind(device)
    .bind(at - 3_000_000)
    .bind(at)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn history_shows_the_owner_everyone_and_another_administrator_members_and_their_own() {
    let s = server().await;
    let (sam, sam_id) = owner(&s).await;
    let (jordan, jordan_id) = join(&s, &sam, "Jordan", "administrator").await;
    let (priya, priya_id) = join(&s, &sam, "Priya", "member").await;
    play(&s, sam_id, 1, "Sam's Mac").await;
    play(&s, jordan_id, 2, "Jordan's phone").await;
    play(&s, priya_id, 3, "Living Room Apple TV").await;

    let (status, page) = call(&s, Method::GET, "/api/v1/activity/history", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let names = |page: &Value| {
        page["items"].as_array().unwrap().iter().map(|p| p["profile"]["name"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(&page), [json!("Sam"), json!("Jordan"), json!("Priya")]);
    assert_eq!(page["kept"], "1y");
    let first = &page["items"][0];
    assert_eq!((first["work"]["title"].as_str(), first["method"].as_str()), (Some("Heat"), Some("transcode")));
    assert_eq!(first["device"]["app"], "Swiftfin");
    assert_eq!(first["finished"], false);

    let (status, page) = call(&s, Method::GET, "/api/v1/activity/history", Some(&jordan), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(names(&page), [json!("Jordan"), json!("Priya")]);
    let devices = page["choices"]["devices"].as_array().unwrap();
    assert_eq!(devices, &[json!("Jordan's phone"), json!("Living Room Apple TV")]);
    // Naming the owner answers as an unknown profile does.
    let uri = format!("/api/v1/activity/history?profile={sam_id}");
    let (status, page) = call(&s, Method::GET, &uri, Some(&jordan), None).await;
    assert_eq!((status, page["items"].as_array().unwrap().len()), (StatusCode::OK, 0));

    // A member isn't an administrator.
    let (status, _) = call(&s, Method::GET, "/api/v1/activity/history", Some(&priya), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&s, Method::GET, "/api/v1/activity/history", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(&s, Method::GET, "/api/v1/activity/history?before=nonsense", Some(&sam), None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn how_long_plays_are_kept_is_asked_about_before_it_shortens() {
    let s = server().await;
    let (sam, sam_id) = owner(&s).await;
    play(&s, sam_id, 10, "TV").await;
    play(&s, sam_id, 200, "TV").await;
    let (status, kept) = call(&s, Method::GET, "/api/v1/server/history", Some(&sam), None).await;
    assert_eq!((status, kept), (StatusCode::OK, json!({ "keep": "1y" })));
    let (status, out) = call(&s, Method::GET, "/api/v1/server/history/kept-out?keep=3m", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((&out["plays"], &out["any"]), (&json!(1), &json!(true)));
    assert!(out["before"].as_str().unwrap().starts_with("2026-08-18"), "{out}");
    let (status, _) = call(&s, Method::PUT, "/api/v1/server/history", Some(&sam), Some(json!({ "keep": "3m" }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, kept) = call(&s, Method::GET, "/api/v1/server/history", Some(&sam), None).await;
    assert_eq!(kept["keep"], "3m");
    let (status, _) = call(&s, Method::PUT, "/api/v1/server/history", Some(&sam), Some(json!({ "keep": "6m" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, out) = call(&s, Method::GET, "/api/v1/server/history/kept-out?keep=forever", Some(&sam), None).await;
    assert_eq!((status, out), (StatusCode::OK, json!({ "any": false })));
}

#[tokio::test]
async fn the_servers_numbers_are_the_same_for_every_administrator() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let (jordan, _) = join(&s, &sam, "Jordan", "administrator").await;
    let (priya, _) = join(&s, &sam, "Priya", "member").await;
    let sample = playback::Sample {
        at: NOW_MS,
        cpu_computer: 23.44,
        cpu_bosh: 11.0,
        memory_used: 4_000_000_000,
        memory_total: 8_000_000_000,
        memory_bosh: 600_000_000,
        ..playback::Sample::default()
    };
    s.machine.record(sample).await;
    let (status, numbers) = call(&s, Method::GET, "/api/v1/activity/server", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{numbers}");
    assert_eq!(numbers["now"]["cpu_computer"], json!(23.4));
    assert_eq!(numbers["hour"].as_array().unwrap().len(), 1);
    assert_eq!(numbers["transcoder"]["up"], false);
    let disks = numbers["disks"].as_array().unwrap();
    assert!(!disks.is_empty());
    assert_eq!(disks[0]["holds"][0]["what"], "data");
    let (_, for_jordan) = call(&s, Method::GET, "/api/v1/activity/server", Some(&jordan), None).await;
    assert_eq!(for_jordan["now"], numbers["now"]);
    let (status, _) = call(&s, Method::GET, "/api/v1/activity/server", Some(&priya), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for (range, buckets) in [("24h", 24), ("7d", 7), ("30d", 30)] {
        let uri = format!("/api/v1/activity/dashboard?range={range}");
        let (status, dashboard) = call(&s, Method::GET, &uri, Some(&sam), None).await;
        assert_eq!(status, StatusCode::OK, "{dashboard}");
        assert_eq!(dashboard["buckets"].as_array().unwrap().len(), buckets);
        assert_eq!(dashboard["range"], range);
    }
    let (status, _) = call(&s, Method::GET, "/api/v1/activity/dashboard?range=1y", Some(&sam), None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// A request from `address`, as the server's listener gives it, read to
/// its end.
async fn from(s: &Server, address: &str, uri: &str, cookie: Option<&str>) -> StatusCode {
    let mut request =
        Request::builder().uri(uri).header(header::USER_AGENT, "Mozilla/5.0 (Windows NT 10.0) Firefox/140.0");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let mut request = request.body(Body::empty()).unwrap();
    let peer: std::net::SocketAddr = format!("{address}:50000").parse().unwrap();
    request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
    let response = s.api.router().oneshot(request).await.unwrap();
    let status = response.status();
    let _ = response.into_body().collect().await.unwrap();
    status
}

#[tokio::test]
async fn who_bosh_sends_to_is_counted_by_profile_and_shown_as_activity_shows_profiles() {
    let s = server().await;
    let (sam, sam_profile) = owner(&s).await;
    let (jordan, jordan_profile) = join(&s, &sam, "Jordan", "administrator").await;
    let (priya, _) = join(&s, &sam, "Priya", "member").await;
    s.machine.tally();
    assert_eq!(from(&s, "192.168.1.20", "/api/v1/me", Some(&sam)).await, StatusCode::OK);
    // No sign-in at Sam's address: Sam's.
    assert_eq!(from(&s, "192.168.1.20", "/api/v1/server", None).await, StatusCode::OK);
    assert_eq!(from(&s, "203.0.113.9", "/api/v1/me", Some(&jordan)).await, StatusCode::OK);
    // No sign-in, nowhere anyone is.
    assert_eq!(from(&s, "198.51.100.7", "/api/v1/server", None).await, StatusCode::OK);
    s.clock.advance(std::time::Duration::from_secs(10));
    s.machine.tally();

    let (status, sending) = call(&s, Method::GET, "/api/v1/activity/sending", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{sending}");
    let items = sending["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{sending}");
    let line = |profile: Uuid| items.iter().find(|i| i["profile"]["id"] == json!(profile)).unwrap();
    let sam_line = line(sam_profile);
    assert_eq!(sam_line["profile"]["name"], "Sam");
    assert_eq!((sam_line["address"].as_str(), sam_line["home"].as_bool()), (Some("192.168.1.20"), Some(true)));
    assert_eq!(sam_line["device"]["kind"], "browser");
    assert!(sam_line["device"]["user_agent"].as_str().unwrap().contains("Firefox"), "{sam_line}");
    assert_eq!(line(jordan_profile)["home"], false);
    let stranger = items.iter().find(|i| i["profile"].is_null()).unwrap();
    assert_eq!((stranger["address"].as_str(), stranger["device"].is_null()), (Some("198.51.100.7"), true));
    // The answers' bytes, over 10 seconds, in kbps: none rounds to nothing.
    assert!(items.iter().all(|i| i["kbps"].as_u64().is_some_and(|k| k > 0)), "{sending}");
    let kbps: u64 = items.iter().map(|i| i["kbps"].as_u64().unwrap()).sum();
    assert_eq!((sending["clients"].as_u64(), sending["kbps"].as_u64()), (Some(3), Some(kbps)), "{sending}");

    // Jordan sees members' and their own, never the owner's.
    let (_, for_jordan) = call(&s, Method::GET, "/api/v1/activity/sending", Some(&jordan), None).await;
    let theirs = for_jordan["items"].as_array().unwrap();
    assert_eq!(theirs.len(), 2, "{for_jordan}");
    assert!(theirs.iter().all(|i| i["profile"]["id"] != json!(sam_profile)));
    let (status, _) = call(&s, Method::GET, "/api/v1/activity/sending", Some(&priya), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_dashboard_adds_up_what_was_sent_at_home_and_away() {
    let s = server().await;
    let (sam, _) = owner(&s).await;
    let sample =
        |at, sent_home, sent_away| playback::Sample { at, sent_home, sent_away, ..playback::Sample::default() };
    // Two samples in one minute, kept once the next minute's first comes.
    s.machine.record(sample(NOW_MS - 3 * 60_000, 4_000_000, 1_000)).await;
    s.machine.record(sample(NOW_MS - 3 * 60_000 + 10_000, 6_000_000, 2_000)).await;
    s.machine.record(sample(NOW_MS - 60_000, 1, 1)).await;
    let (status, dashboard) = call(&s, Method::GET, "/api/v1/activity/dashboard?range=24h", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{dashboard}");
    let buckets = dashboard["buckets"].as_array().unwrap();
    let sum = |field: &str| buckets.iter().filter_map(|b| b[field].as_i64()).sum::<i64>();
    assert_eq!((sum("sent_home"), sum("sent_away")), (10_000_000, 3_000));
    assert!(buckets[0].get("sent_home").is_none(), "an hour with no minutes says nothing");
}

/// Plays brought from Plex (moving-in.md#watch-state-and-history) are in
/// History but not in the dashboard's plays: this server never streamed
/// them.
#[tokio::test]
async fn plays_brought_from_plex_are_in_history_but_not_on_the_dashboard() {
    let s = server().await;
    let (sam, sam_id) = owner(&s).await;
    play(&s, sam_id, 1, "Sam's Mac").await;
    play(&s, sam_id, 2, "Living Room TV").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE history SET device_kind = 'plex', app = 'Plex', method = 'direct', plex_play = 'machine:11'
         WHERE device = 'Living Room TV'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let (status, page) = call(&s, Method::GET, "/api/v1/activity/history", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let kinds: Vec<&str> =
        page["items"].as_array().unwrap().iter().map(|p| p["device"]["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["jellyfin", "plex"], "both in History, newest first");

    let (status, dashboard) = call(&s, Method::GET, "/api/v1/activity/dashboard?range=7d", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{dashboard}");
    let buckets = dashboard["buckets"].as_array().unwrap();
    let sum = |field: &str| buckets.iter().map(|b| b["plays"][field].as_u64().unwrap()).sum::<u64>();
    assert_eq!((sum("direct"), sum("streamed"), sum("video")), (0, 0, 1), "only the play streamed here");
}
