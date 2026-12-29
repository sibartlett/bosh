//! The extension on the real front router, including open response bodies.
mod credentials;
mod custom_rows;
mod preferences;
mod ratings_order;
mod similar_progress;

use super::*;
use tokio::time::timeout;

mod messages_avatars;

const SETTINGS: &str = "/Moonfin/Settings";
const STREAM: &str = "/Moonfin/Settings/Stream";
const MOBILE: &str = "/Moonfin/Settings/Profile/mobile";
const EVENT: &[u8] = b"data: {\"type\":\"settingsUpdated\"}\n\n";

const SECRET: [u8; 32] = [53; 32];

async fn keyed_server() -> Server {
    let s = server().await;
    s.accounts.clone().with_secret_key(&SECRET);
    s
}

async fn saved_after_restart(s: &Server, token: &str) -> accounts::moonbase::Saved {
    s.db.close().await;
    let db = db::Db::open(&s._dir.path().join("bosh.db")).await.unwrap();
    let accounts = accounts::Accounts::new(Context::new(s.clock.clone(), Arc::new(SeededRandom::new(9))), db);
    let viewer = accounts.jellyfin_token(token).await.unwrap().unwrap();
    accounts.moonbase_settings(&viewer).await.unwrap().unwrap()
}

async fn event(body: &mut Body) -> Option<bytes::Bytes> {
    timeout(Duration::from_secs(3), body.frame()).await.unwrap().map(|frame| frame.unwrap().into_data().unwrap())
}

async fn stream(s: &Server, token: &str) -> Body {
    let answer = s.app(Method::GET, STREAM, None, token).await;
    assert_eq!(answer.status(), 200);
    assert_eq!(answer.headers()[header::CONTENT_TYPE], "text/event-stream");
    let mut body = answer.into_body();
    assert_eq!(event(&mut body).await.unwrap(), ":connected\n\n");
    body
}

async fn save(s: &Server, token: &str, body: Value) -> Value {
    let answer = s.app(Method::POST, SETTINGS, Some(body), token).await;
    assert_eq!(answer.status(), 200);
    json(answer).await
}

#[tokio::test]
async fn discovery_and_settings_require_authentication() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    for path in ["/Moonfin/Ping", "/moonfin/ping?profile=desktop"] {
        assert_eq!(s.web(Method::GET, path, None).await.status(), 401);
        assert_eq!(s.app(Method::GET, path, None, "invalid").await.status(), 401);
        let response = s.app(Method::GET, path, None, &token).await;
        assert_eq!(response.status(), 200);
        let ping = json(response).await;
        assert_eq!(ping["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(ping["installed"], true);
        assert_eq!(ping["settingsSyncEnabled"], true);
        assert_eq!(ping["recommendationsSupported"], true);
        assert_eq!(ping["pushSupported"], false);
        assert_eq!(ping["messagesSupported"], false);
        assert_eq!(ping["avatarsSupported"], false);
        assert!(ping.get("defaultSettings").is_none());
    }
    let unknown = "/Moonfin/Ping?profile=unknown";
    assert_eq!(s.web(Method::GET, unknown, None).await.status(), 401);
    assert_eq!(s.app(Method::GET, unknown, None, &token).await.status(), 400);
    for (method, path) in [
        (Method::GET, "/Moonfin/Defaults"),
        (Method::GET, SETTINGS),
        (Method::HEAD, SETTINGS),
        (Method::POST, SETTINGS),
        (Method::DELETE, SETTINGS),
        (Method::GET, STREAM),
        (Method::GET, "/Moonfin/Settings/Resolved/tv"),
        (Method::POST, MOBILE),
        (Method::DELETE, MOBILE),
    ] {
        assert_eq!(s.web(method, path, None).await.status(), 401);
    }
    for path in ["/Moonfin/Settings/Resolved/other", SETTINGS, "/Moonfin/Settings/Resolved/global"] {
        let expected = if path.ends_with("other") { 400 } else { 404 };
        assert_eq!(s.app(Method::GET, path, None, &token).await.status(), expected);
    }
    assert_eq!(json(s.app(Method::GET, "/Moonfin/Defaults", None, &token).await).await, json!({}));
}

#[tokio::test]
async fn projected_envelope_survives_restart_and_leaves_display_preferences_alone() {
    let s = keyed_server().await;
    let (token, user) = s.sign_in().await;
    let display = "/DisplayPreferences/usersettings?client=moonfin";
    let prefs = json!({"CustomPrefs":{"choice":"keep"}});
    assert_eq!(s.app(Method::POST, display, Some(prefs), &token).await.status(), 204);
    let body = json!({
        "clientId":"marker", "settings":{
            "schemaVersion":2, "lastUpdatedBy":"marker", "lastUpdated":42, "syncEnabled":false,
            "global":{"use24HourClock":true, "token":"marker", "tmdbApiKey":"marker"},
            "desktop":{"autoplayNextEpisode":false, "mdblistApiKey":"marker"},
            "mobile":{"use24HourClock":false, "seerrApiKey":"marker"},
            "tv":{"autoplayNextEpisode":true, "nested":{"password":"marker"}},
            "unsupported":{"use24HourClock":false}
        }
    });
    let profile = Uuid::parse_str(&user).unwrap();
    assert_eq!(save(&s, &token, body).await, json!({"Success":true, "Created":true, "UserId":profile.to_string()}));
    let head = s.app(Method::HEAD, SETTINGS, None, &token).await;
    assert_eq!(head.status(), 200);
    assert!(bytes(head).await.is_empty());
    let expected = json!({
        "schemaVersion":2, "lastUpdated":1_795_000_000_000i64, "lastUpdatedBy":"unknown", "syncEnabled":true,
        "global":{"use24HourClock":true}, "desktop":{"autoplayNextEpisode":false},
        "mobile":{"use24HourClock":false}, "tv":{"autoplayNextEpisode":true}
    });
    assert_eq!(json(s.app(Method::GET, SETTINGS, None, &token).await).await, expected);
    assert_eq!(json(s.app(Method::GET, display, None, &token).await).await["CustomPrefs"]["choice"], "keep");
    let saved = saved_after_restart(&s, &token).await;
    assert_eq!(saved.settings.desktop["autoplayNextEpisode"], false);
    assert_eq!(saved.settings.mobile["use24HourClock"], false);
}

#[tokio::test]
async fn malformed_and_oversized_writes_are_atomic_and_do_not_echo() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    save(&s, &token, json!({"settings":{"global":{"use24HourClock":true}}})).await;
    let mut events = stream(&s, &token).await;
    for body in [
        json!({}),
        json!({"settings":[]}),
        json!({"settings":{"global":null}}),
        json!({"settings":{"schemaVersion":3,"global":{"use24HourClock":false}}}),
        json!({"settings":{"global":{"use24HourClock":false},"tv":{"autoplayNextEpisode":1}}}),
        json!({"settings":{"global":{"use24HourClock":null}}}),
        json!({"settings":{"global":{"use24HourClock":"marker"}}}),
        json!({"mergeMode":"replace","settings":{"desktop":{"password":"marker"}}}),
        json!({"mergeMode":"other","settings":{"global":{"use24HourClock":false}}}),
    ] {
        let response = s.app(Method::POST, SETTINGS, Some(body), &token).await;
        assert_eq!(response.status(), 400);
        assert!(bytes(response).await.is_empty());
    }
    for (body, status) in [("{\"marker\":".to_string(), 400), ("x".repeat(256 * 1024 + 1), 413)] {
        let request = Request::post(MOBILE)
            .header("x-emby-token", &token)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = s.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        assert!(bytes(response).await.is_empty());
    }
    assert_eq!(s.app(Method::POST, MOBILE, None, &token).await.status(), 415);
    let data = json(s.app(Method::GET, SETTINGS, None, &token).await).await;
    assert_eq!(data["global"], json!({"use24HourClock":true}));
    assert!(timeout(Duration::from_millis(50), events.frame()).await.is_err());
}

#[tokio::test]
async fn concurrent_merges_coalesce_and_resets_invalidate_without_echoes() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let second = json(s.home_assistant_signs_in(PASSWORD).await).await;
    let peer = second["AccessToken"].as_str().unwrap();
    let mut events = stream(&s, peer).await;
    let a = json!({"settings":{"global":{"use24HourClock":true}}});
    let b = json!({"settings":{"global":{"autoplayNextEpisode":false}}});
    let (left, right) = tokio::join!(save(&s, &token, a.clone()), save(&s, peer, b));
    assert_ne!(left["Created"], right["Created"]);
    assert_eq!(event(&mut events).await.unwrap(), EVENT);
    save(&s, &token, a).await;
    assert!(timeout(Duration::from_millis(50), events.frame()).await.is_err());
    let merged = json!({"use24HourClock":true,"autoplayNextEpisode":false});
    for (name, clock) in [("desktop", false), ("mobile", true), ("tv", false), ("global", true)] {
        let path = format!("{SETTINGS}/Profile/{name}");
        let body = json!({"clientId":"marker","profile":{"use24HourClock":clock,"token":"marker"}});
        assert_eq!(s.app(Method::POST, &path, Some(body), &token).await.status(), 200);
        let read = format!("{SETTINGS}/Resolved/{name}");
        let values = json(s.app(Method::GET, &read, None, peer).await).await;
        assert_eq!(values, json!({"use24HourClock":clock,"autoplayNextEpisode":false}));
        if name == "global" {
            assert_eq!(s.app(Method::DELETE, &path, None, peer).await.status(), 400);
        } else {
            assert_eq!(event(&mut events).await.unwrap(), EVENT);
            assert_eq!(s.app(Method::DELETE, &path, None, peer).await.status(), 200);
            assert_eq!(event(&mut events).await.unwrap(), EVENT);
            assert_eq!(json(s.app(Method::GET, &read, None, &token).await).await, merged);
        }
    }
    drop(events);
    let mut events = stream(&s, peer).await;
    save(&s, &token, json!({"mergeMode":"replace","settings":{"mobile":{"use24HourClock":false}}})).await;
    assert_eq!(event(&mut events).await.unwrap(), EVENT);
    assert_eq!(s.app(Method::GET, "/Moonfin/Settings/Resolved/tv", None, peer).await.status(), 404);
    assert_eq!(s.app(Method::DELETE, SETTINGS, None, &token).await.status(), 200);
    assert_eq!(event(&mut events).await.unwrap(), EVENT);
    assert_eq!(s.app(Method::HEAD, SETTINGS, None, peer).await.status(), 404);
}

#[tokio::test]
async fn same_account_profiles_and_their_streams_stay_separate_even_for_admins() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (guest, theirs) = guest_sign_in(&s, &user).await;
    let mut events = stream(&s, &theirs).await;
    let mut ours = stream(&s, &token).await;
    save(&s, &theirs, json!({"settings":{"global":{"use24HourClock":true}}})).await;
    assert_eq!(event(&mut events).await.unwrap(), EVENT);
    assert!(timeout(Duration::from_millis(50), ours.frame()).await.is_err());
    assert_eq!(s.app(Method::GET, SETTINGS, None, &token).await.status(), 404);
    for path in [format!("{SETTINGS}/{guest}"), format!("{SETTINGS}?userId={user}&UserId={guest}")] {
        for method in [Method::GET, Method::POST, Method::DELETE] {
            assert_eq!(s.app(method, &path, None, &token).await.status(), 404);
        }
    }
    save(&s, &token, json!({"settings":{"global":{"use24HourClock":false}}})).await;
    assert_eq!(event(&mut ours).await.unwrap(), EVENT);
    assert!(timeout(Duration::from_millis(50), events.frame()).await.is_err());
    assert_eq!(json(s.app(Method::GET, SETTINGS, None, &theirs).await).await["global"]["use24HourClock"], true);
}

#[tokio::test]
async fn streams_are_bounded_and_recheck_even_a_pending_update_after_revocation() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let mut streams = Vec::new();
    for _ in 0..8 {
        streams.push(stream(&s, &token).await);
    }
    assert_eq!(s.app(Method::GET, STREAM, None, &token).await.status(), 429);
    streams.clear();
    let mut events = stream(&s, &token).await;
    save(&s, &token, json!({"settings":{"global":{"use24HourClock":false}}})).await;
    let viewer = s.accounts.jellyfin_token(&token).await.unwrap().unwrap();
    s.accounts.end_jellyfin_token(viewer.id).await.unwrap();
    assert!(event(&mut events).await.is_none());
    for path in [STREAM, SETTINGS] {
        assert_eq!(s.app(Method::GET, path, None, &token).await.status(), 401);
    }
    let (again, _) = s.sign_in().await;
    let mut events = stream(&s, &again).await;
    assert_eq!(s.app(Method::POST, "/Sessions/Logout", None, &again).await.status(), 204);
    assert!(event(&mut events).await.is_none());
}

#[tokio::test]
async fn replacing_a_credential_ends_the_old_stream_and_refuses_a_late_save_even_when_the_id_survives() {
    let s = server().await;
    let made = json(s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({"name":"Player"}))).await).await;
    let password = made["password"].as_str().unwrap();
    let login = json(s.home_assistant_signs_in(password).await).await;
    let old = login["AccessToken"].as_str().unwrap();
    let viewer = s.accounts.jellyfin_token(old).await.unwrap().unwrap();
    let mut events = stream(&s, old).await;
    let next = json(s.home_assistant_signs_in(password).await).await;
    let new = next["AccessToken"].as_str().unwrap();
    assert_eq!(viewer.id, s.accounts.jellyfin_token(new).await.unwrap().unwrap().id);
    let late = s.accounts.edit_moonbase_settings(&viewer, old).await;
    assert!(matches!(late, Err(accounts::AccountsError::NotFound)));
    assert_eq!(s.app(Method::GET, SETTINGS, None, new).await.status(), 404);
    save(&s, new, json!({"settings":{"global":{"use24HourClock":false}}})).await;
    assert!(event(&mut events).await.is_none());
}
