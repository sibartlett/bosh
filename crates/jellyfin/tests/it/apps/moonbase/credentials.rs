//! Synthetic values only. A Moonfin sign-in can read its own profile's keys.
use super::*;

const READ: &str = "/Moonfin/Settings/Resolved/mobile";
const MARKER: &str = "synthetic-private-tmdb";

async fn resolved(s: &Server, token: &str, target: &str) -> Value {
    let path = format!("{SETTINGS}/Resolved/{target}");
    let response = s.app(Method::GET, &path, None, token).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "private, no-store");
    json(response).await
}

#[tokio::test]
async fn keys_inherit_independently_and_only_a_reset_removes_them() {
    let s = keyed_server().await;
    let (token, _) = s.sign_in().await;
    let log = tempfile::NamedTempFile::new().unwrap();
    let subscriber =
        tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(log.reopen().unwrap()).finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::debug!("begin sync");
    let mut events = stream(&s, &token).await;
    let global = json!({"tmdbApiKey":MARKER,"mdblistApiKey":"synthetic-mdb"});
    let body = json!({"settings":{"global":global}});
    assert_eq!(save(&s, &token, body.clone()).await["Created"], true);
    assert_eq!(event(&mut events).await.unwrap(), EVENT);
    assert_eq!(save(&s, &token, body).await["Created"], false);
    assert!(timeout(Duration::from_millis(50), events.frame()).await.is_err());
    for path in [SETTINGS, "/Moonfin/Ping", "/Moonfin/Defaults"] {
        let answer = json(s.app(Method::GET, path, None, &token).await).await.to_string();
        assert!(!answer.contains("synthetic") && !answer.contains("ApiKey"));
    }
    assert_eq!(resolved(&s, &token, "mobile").await, global);
    let upload = json!({"clientId":"moonfin-flutter","profile":{"tmdbApiKey":"synthetic-mobile"}});
    assert_eq!(s.app(Method::POST, MOBILE, Some(upload), &token).await.status(), 200);
    assert_eq!(event(&mut events).await.unwrap(), EVENT);
    let mobile = json!({"tmdbApiKey":"synthetic-mobile","mdblistApiKey":"synthetic-mdb"});
    for blank in [json!(null), json!(""), json!(" \t "), json!("null")] {
        save(&s, &token, json!({"settings":{"mobile":{"tmdbApiKey":blank,"use24HourClock":false}}})).await;
    }
    save(&s, &token, json!({"mergeMode":"replace","settings":{"tv":{"use24HourClock":true,"tmdbApiKey":null}}})).await;
    assert_eq!(resolved(&s, &token, "MoBiLe").await, mobile);
    assert_eq!(resolved(&s, &token, "desktop").await, global);
    save(&s, &token, json!({"settings":{"global":{"mdblistApiKey":"synthetic-new"}}})).await;
    assert_eq!(resolved(&s, &token, "mobile").await["mdblistApiKey"], "synthetic-new");
    assert_eq!(s.app(Method::DELETE, MOBILE, None, &token).await.status(), 200);
    assert_eq!(resolved(&s, &token, "mobile").await["tmdbApiKey"], MARKER);
    assert_eq!(s.app(Method::DELETE, SETTINGS, None, &token).await.status(), 200);
    for path in [READ, SETTINGS, "/Moonfin/Settings/Resolved/tv"] {
        assert_eq!(s.app(Method::GET, path, None, &token).await.status(), 404);
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM moonbase_keys").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(count, 0);
    let lines = std::fs::read_to_string(log.path()).unwrap();
    assert!(lines.contains("begin sync"));
    assert!(!lines.contains("synthetic-"));
}

#[tokio::test]
async fn only_two_bounded_direct_fields_are_accepted_and_failed_saves_are_atomic() {
    let s = keyed_server().await;
    let (token, _) = s.sign_in().await;
    let body = json!({"tmdbApiKey":MARKER,"settings":{"mdblistApiKey":MARKER,"mobile":{
        "tmdbAPIKey":MARKER,"mdbListApiKey":MARKER,"nested":{"tmdbApiKey":MARKER},
        "seerrApiKey":MARKER,"token":MARKER,"accessToken":MARKER,"use24HourClock":true}}});
    save(&s, &token, body).await;
    for invalid in [
        json!(true),
        json!(1),
        json!([MARKER]),
        json!({"value":MARKER}),
        json!("ab cd"),
        json!("a\nb"),
        json!("a\u{0}b"),
        json!("https://example.invalid"),
        json!("a".repeat(2049)),
        json!(token),
    ] {
        let body = json!({"settings":{"mobile":{"use24HourClock":false,"tmdbApiKey":MARKER,"mdblistApiKey":invalid}}});
        let response = s.app(Method::POST, SETTINGS, Some(body), &token).await;
        assert_eq!(response.status(), 400);
        assert!(bytes(response).await.is_empty());
    }
    let request = Request::post(MOBILE)
        .header("x-emby-token", &token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"profile":{"tmdbApiKey":"one","tmdbApiKey":"two"}}"#))
        .unwrap();
    assert_eq!(s.router.clone().oneshot(request).await.unwrap().status(), 400);
    assert_eq!(resolved(&s, &token, "mobile").await, json!({"use24HourClock":true}));
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("CREATE TRIGGER fail_save BEFORE UPDATE ON moonbase_settings BEGIN SELECT RAISE(ABORT, 'test'); END;")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let upload = json!({"profile":{"tmdbApiKey":MARKER,"use24HourClock":false}});
    assert_eq!(s.app(Method::POST, MOBILE, Some(upload), &token).await.status(), 500);
    assert_eq!(resolved(&s, &token, "mobile").await, json!({"use24HourClock":true}));
}

#[tokio::test]
async fn switching_accounts_or_profiles_never_transfers_keys_and_profile_deletion_cascades() {
    let s = keyed_server().await;
    let (token, user) = s.sign_in().await;
    let made = s.web(Method::POST, "/api/v1/accounts", Some(json!({"name":"robin","password":PASSWORD}))).await;
    assert_eq!(made.status(), 201);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET password_change_needed = 0 WHERE name = 'robin'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let body = json!({"Username":"robin","Pw":PASSWORD});
    let login =
        json(s.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", APP)]).await).await;
    let other = login["AccessToken"].as_str().unwrap();
    let (guest, theirs) = guest_sign_in(&s, &user).await;
    save(&s, &theirs, json!({"settings":{"global":{"tmdbApiKey":MARKER},"mobile":{"mdblistApiKey":"synthetic"}}}))
        .await;
    for actor in [token.as_str(), other] {
        assert_eq!(s.app(Method::GET, READ, None, actor).await.status(), 404);
        assert_eq!(s.app(Method::GET, &format!("{READ}?userId={guest}"), None, actor).await.status(), 404);
        assert_eq!(s.app(Method::DELETE, &format!("{SETTINGS}?userId={guest}"), None, actor).await.status(), 404);
    }
    assert_eq!(resolved(&s, &theirs, "mobile").await["tmdbApiKey"], MARKER);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM profiles WHERE id = ?").bind(guest).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.app(Method::GET, READ, None, &theirs).await.status(), 401);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM moonbase_keys").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn reset_rejects_a_slow_upload_but_a_later_local_copy_can_sync_again() {
    let s = keyed_server().await;
    let (token, _) = s.sign_in().await;
    let upload = json!({"profile":{"tmdbApiKey":MARKER,"use24HourClock":false}});
    for path in [MOBILE, SETTINGS] {
        let (started, reading) = tokio::sync::oneshot::channel();
        let (finish, end) = tokio::sync::oneshot::channel();
        let data = upload.to_string();
        let body = futures_util::stream::once(async move {
            started.send(()).unwrap();
            end.await.unwrap();
            Ok::<_, std::io::Error>(bytes::Bytes::from(data))
        });
        let request = Request::post(MOBILE)
            .header("x-emby-token", &token)
            .header("content-type", "application/json")
            .body(Body::from_stream(body))
            .unwrap();
        let saving = tokio::spawn(s.router.clone().oneshot(request));
        reading.await.unwrap();
        assert_eq!(s.app(Method::DELETE, path, None, &token).await.status(), 200);
        finish.send(()).unwrap();
        assert_eq!(saving.await.unwrap().unwrap().status(), 409);
        assert_eq!(s.app(Method::GET, READ, None, &token).await.status(), 404);
        assert_eq!(s.app(Method::POST, MOBILE, Some(upload.clone()), &token).await.status(), 200);
        assert_eq!(resolved(&s, &token, "mobile").await, upload["profile"]);
    }
}

#[tokio::test]
async fn revocation_during_a_resolved_read_prevents_delivery() {
    let s = keyed_server().await;
    let (token, _) = s.sign_in().await;
    save(&s, &token, json!({"settings":{"global":{"tmdbApiKey":MARKER}}})).await;
    let mut tx = s.db.write().await.unwrap();
    let request = Request::get(READ).header("x-emby-token", &token).body(Body::empty()).unwrap();
    let reading = tokio::spawn(s.router.clone().oneshot(request));
    timeout(Duration::from_secs(3), async {
        while s.db.waiting_to_write() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    sqlx::query("DELETE FROM jellyfin_tokens").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let answer = reading.await.unwrap().unwrap();
    assert_eq!(answer.status(), 401);
    assert!(bytes(answer).await.is_empty());
}

#[tokio::test]
async fn sealed_values_cannot_move_between_profiles_devices_or_providers() {
    let s = keyed_server().await;
    let (token, user) = s.sign_in().await;
    let (guest, theirs) = guest_sign_in(&s, &user).await;
    save(&s, &token, json!({"settings":{"global":{"tmdbApiKey":MARKER,"use24HourClock":true}}})).await;
    save(&s, &theirs, json!({"settings":{"global":{"use24HourClock":true}}})).await;
    let mut tx = s.db.write().await.unwrap();
    let profile = Uuid::parse_str(&user).unwrap();
    for (id, target, field) in
        [(guest, "global", "tmdbApiKey"), (profile, "mobile", "tmdbApiKey"), (profile, "global", "mdblistApiKey")]
    {
        sqlx::query(
            "INSERT INTO moonbase_keys SELECT ?, ?, ?, nonce, sealed FROM moonbase_keys
                     WHERE profile_id = ? AND target = 'global' AND field = 'tmdbApiKey'",
        )
        .bind(id)
        .bind(target)
        .bind(field)
        .bind(profile)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let ordinary = json!({"use24HourClock":true});
    assert_eq!(resolved(&s, &theirs, "global").await, ordinary);
    assert_eq!(resolved(&s, &token, "mobile").await, ordinary);
    assert_eq!(resolved(&s, &token, "global").await, json!({"use24HourClock":true,"tmdbApiKey":MARKER}));
    let upload = json!({"profile":{"tmdbApiKey":"new","use24HourClock":false}});
    assert_eq!(s.app(Method::POST, MOBILE, Some(upload), &token).await.status(), 503);
    assert_eq!(resolved(&s, &token, "mobile").await, ordinary);
    assert_eq!(s.app(Method::DELETE, MOBILE, None, &token).await.status(), 200);
    assert_eq!(resolved(&s, &token, "mobile").await["tmdbApiKey"], MARKER);
}

#[tokio::test]
async fn a_database_backup_requires_the_matching_server_key_even_after_reset() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let upload = json!({"settings":{"global":{"tmdbApiKey":MARKER,"use24HourClock":false}}});
    assert_eq!(s.app(Method::POST, SETTINGS, Some(upload.clone()), &token).await.status(), 503);
    assert_eq!(s.app(Method::GET, SETTINGS, None, &token).await.status(), 404);
    s.accounts.clone().with_secret_key(&SECRET);
    save(&s, &token, upload).await;
    let backup = s._dir.path().join("copy.db");
    s.db.copy_to(&backup).await.unwrap();
    assert!(!std::fs::read(&backup).unwrap().windows(MARKER.len()).any(|w| w == MARKER.as_bytes()));
    assert_eq!(s.app(Method::DELETE, SETTINGS, None, &token).await.status(), 200);
    let db = db::Db::open(&backup).await.unwrap();
    for key in [None, Some([42; 32]), Some(SECRET)] {
        let context = Context::new(s.clock.clone(), Arc::new(SeededRandom::new(9)));
        let mut accounts = accounts::Accounts::new(context, db.clone());
        if let Some(key) = key {
            accounts = accounts.with_secret_key(&key);
        }
        let viewer = accounts.jellyfin_token_checked(&token).await.unwrap().unwrap();
        let edit = accounts.edit_moonbase_settings(&viewer, &token).await.unwrap();
        assert_eq!(json!(edit.settings().global), json!({"use24HourClock":false}));
        let keys = edit.resolved_keys("mobile").await.unwrap();
        if key == Some(SECRET) {
            assert_eq!(keys["tmdbApiKey"], MARKER);
        } else {
            assert!(keys.is_empty());
        }
    }
    db.close().await;
}
