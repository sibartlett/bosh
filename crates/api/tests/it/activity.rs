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

use crate::Served;

const PASSWORD: &str = "correct horse battery";
const NOW_MS: i64 = 1_795_000_000_000;
const BAD_AFTER: &str = "That page's place can't be read: start from the first page.";

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    api: Served,
    accounts: Accounts,
    machine: playback::Machine,
    clock: Arc<ManualClock>,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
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
    Server { _dir: dir, db, api: api.into(), accounts, machine, clock }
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
    let (status, refused) = call(&s, Method::GET, "/api/v1/activity/history?after=nonsense", Some(&sam), None).await;
    assert_eq!((status, refused["message"].as_str()), (StatusCode::BAD_REQUEST, Some(BAD_AFTER)), "{refused}");
}

#[tokio::test]
async fn an_episode_played_says_where_it_is_in_its_shows_own_order() {
    let s = server().await;
    let (sam, sam_id) = owner(&s).await;
    play(&s, sam_id, 1, "TV").await;
    // The show goes by its discs: what aired as season 1, episode 9 is season 2, episode 3 there.
    let (show, season, episode) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let mut tx = s.db.write().await.unwrap();
    for (id, kind, parent, index, title) in [
        (show, "show", None, None, "Firefly"),
        (season, "season", Some(show), Some(2), "Season 2"),
        (episode, "episode", Some(season), Some(3), "Bushwhacked"),
    ] {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, parent_id, \"index\", language, title, sort_title, origin, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, 'en', ?6, ?6, 'provider', 1)",
        )
        .bind(id)
        .bind(kind)
        .bind(show)
        .bind(parent)
        .bind(index)
        .bind(title)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO episode_numbers (work_id, \"order\", season, number) VALUES (?1, 'aired', 1, 9)")
        .bind(episode)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO history (id, profile_id, work_id, device_kind, app, started, played, ended, updated, method)
                 VALUES (?1, ?2, ?3, 'browser', 'Bosh', ?4, 1000, ?4, ?4, 'direct')",
    )
    .bind(Uuid::from_u128(5))
    .bind(sam_id)
    .bind(episode)
    .bind(NOW_MS)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let (status, page) = call(&s, Method::GET, "/api/v1/activity/history", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let work = &page["items"][0]["work"];
    assert_eq!((&work["season"], &work["episode"]), (&json!(1), &json!(9.0)), "{work}");
    assert_eq!(work["place"], json!({ "season": 2, "number": 3 }));
    // A film has none.
    assert!(page["items"][1]["work"].get("place").is_none(), "{page}");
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
        measured: Some(playback::machine::Measured {
            cpu_computer: 23.44,
            cpu_bosh: 11.0,
            memory_used: 4_000_000_000,
            memory_total: 8_000_000_000,
            memory_bosh: 600_000_000,
        }),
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
    // Kept though the processor went unread: it says nothing of that.
    assert!(buckets.iter().all(|b| b.get("cpu_computer").is_none() && b.get("memory_used").is_none()), "{dashboard}");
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

/// A play of Heat by `profile`, numbered `n`, started `minutes` before now.
async fn play_at(s: &Server, n: u128, profile: Uuid, minutes: i64) -> String {
    let id = Uuid::from_u128(5000 + n);
    let started = NOW_MS - minutes * 60_000;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Heat', 'heat', 'provider', 1)",
    )
    .bind(Uuid::from_u128(77))
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO history (id, profile_id, work_id, device, device_kind, app, started, played, position, duration,
                              ended, updated, method)
         VALUES (?1, ?2, ?3, 'TV', 'jellyfin', 'Swiftfin', ?4, 60000, 60000, 3600000, ?4 + 60000, ?4, 'direct')",
    )
    .bind(id)
    .bind(profile)
    .bind(Uuid::from_u128(77))
    .bind(started)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id.to_string()
}

/// The plays on each page of History, `limit` a page, from `after`: each
/// page but the last full.
async fn history(s: &Server, cookie: &str, limit: usize, mut after: Option<String>) -> Vec<String> {
    let mut seen = Vec::new();
    loop {
        let mut uri = format!("/api/v1/activity/history?limit={limit}");
        if let Some(after) = &after {
            uri.push_str(&format!("&after={after}"));
        }
        let (status, page) = call(s, Method::GET, &uri, Some(cookie), None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        seen.extend(items.iter().map(|p| p["id"].as_str().unwrap().to_owned()));
        match page.get("next").and_then(Value::as_str) {
            Some(next) => {
                assert_eq!(items.len(), limit, "{page}");
                after = Some(next.to_owned());
            }
            None => return seen,
        }
    }
}

#[tokio::test]
async fn history_pages_the_newest_first_as_plays_come_and_go() {
    let s = server().await;
    let (sam, sam_id) = owner(&s).await;
    // Ties on when they started: by id then, the latest first.
    let mut plays = Vec::new();
    for (n, minutes) in [(1, 10), (2, 20), (3, 20), (4, 30), (5, 20), (6, 40), (7, 50)] {
        plays.push((-minutes, play_at(&s, n, sam_id, minutes).await));
    }
    plays.sort_by(|a, b| b.cmp(a));
    let whole: Vec<String> = plays.into_iter().map(|(_, id)| id).collect();
    assert_eq!(history(&s, &sam, 200, None).await, whole);
    for limit in [1, 3, 5] {
        assert_eq!(history(&s, &sam, limit, None).await, whole, "by {limit}");
    }
    // 50 unless asked.
    for n in 0..50 {
        play_at(&s, 100 + n, sam_id, 600).await;
    }
    let (_, page) = call(&s, Method::GET, "/api/v1/activity/history", Some(&sam), None).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 50);
    assert!(page["next"].is_string());
    let all = history(&s, &sam, 200, None).await;
    assert_eq!(all.len(), 57);

    // The play a page ends on is forgotten, as is one not seen yet; one
    // starts later than the place and one earlier.
    let (_, first) = call(&s, Method::GET, "/api/v1/activity/history?limit=3", Some(&sam), None).await;
    let seen: Vec<String> =
        first["items"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(seen, all[..3]);
    let mut tx = s.db.write().await.unwrap();
    for id in [&seen[2], &all[5]] {
        sqlx::query("DELETE FROM history WHERE id = ?1")
            .bind(id.parse::<Uuid>().unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    play_at(&s, 900, sam_id, 1).await;
    let late = play_at(&s, 901, sam_id, 25).await;
    let rest = history(&s, &sam, 3, first["next"].as_str().map(str::to_owned)).await;
    let mut expected: Vec<String> = all[3..].iter().filter(|id| **id != all[5]).cloned().collect();
    let at = expected.iter().position(|id| *id == whole[4]).unwrap();
    expected.insert(at, late);
    assert_eq!(rest, expected);

    // `limit` and `after`.
    for limit in ["1", "200"] {
        let uri = format!("/api/v1/activity/history?limit={limit}");
        assert_eq!(call(&s, Method::GET, &uri, Some(&sam), None).await.0, StatusCode::OK);
    }
    for limit in ["0", "201", "-1"] {
        let uri = format!("/api/v1/activity/history?limit={limit}");
        let (status, refused) = call(&s, Method::GET, &uri, Some(&sam), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{limit}");
        assert_eq!(refused["message"], "`limit` must be a number from 1 to 200.");
    }
    // Garbage, half a byte, and a box set's place.
    let shaped = format!("{}227822", "0".repeat(32));
    for after in ["zz", "abc", "", "1795000000000.0123", &shaped] {
        let uri = format!("/api/v1/activity/history?after={after}");
        let (status, refused) = call(&s, Method::GET, &uri, Some(&sam), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{after}");
        assert_eq!(refused["message"], BAD_AFTER);
    }
}
