//! Replay the synthetic 3.2.0 uploads from tools/jellyfin/test_moonfin_settings.py
//! through the real router. Keep the inventory independent of the allowlist.
use super::*;

const DESKTOP: &str = "/Moonfin/Settings/Profile/desktop";
const RESOLVED: &str = "/Moonfin/Settings/Resolved/desktop";
const INVENTORY: &str = include_str!("../../../../../../tools/jellyfin/moonfin_settings.jsonl");

async fn get(s: &Server, token: &str, path: &str) -> Value {
    let response = s.app(Method::GET, path, None, token).await;
    assert_eq!(response.status(), 200, "{path}");
    json(response).await
}

fn desktop(custom: bool, keys: bool) -> (Value, Value) {
    let mut profile = json!({});
    let mut expected = json!({});
    for line in INVENTORY.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(name) = row["name"].as_str() else { continue };
        let value = match row["post"].as_str().unwrap() {
            "always" => row["default"].clone(),
            "key" if keys => json!("synthetic-key"),
            "stored" | "pairs" if custom => match name {
                "homeRowImageTypes" => json!("nextup:thumb"),
                "homeRowTypes" => json!(
                    r#"{"all":{"details":true,"type":"modern"},"builtin:nextup":{"imageType":"thumb","type":""}}"#
                ),
                "hideDetailsMediaDescriptionMovie" => json!(true),
                "hideDetailsMediaDescriptionEpisode" => json!(false),
                _ => panic!("unexpected optional field"),
            },
            _ => continue,
        };
        profile[name] = value.clone();
        if row["scope"] == "ordinary" {
            expected[name] = value;
        }
    }
    let rows = expected["homeSections"].as_array_mut().unwrap();
    rows.sort_by_key(|r| r["order"].as_u64().unwrap());
    for (i, row) in rows.iter_mut().enumerate() {
        row["order"] = json!(i);
    }
    (json!({"clientId":"moonfin-flutter","profile":profile}), expected)
}

#[tokio::test]
async fn full_uploads_project_every_ordinary_field_and_survive_restart() {
    let s = keyed_server().await;
    let (token, user) = s.sign_in().await;
    let (_, other) = guest_sign_in(&s, &user).await;
    let second = json(s.home_assistant_signs_in(PASSWORD).await).await;
    let peer = second["AccessToken"].as_str().unwrap();
    let mut events = stream(&s, peer).await;
    let mut theirs = stream(&s, &other).await;
    let mut last = Value::Null;
    for (custom, keys, count) in [(false, false, 411), (false, true, 413), (true, true, 417)] {
        let (body, expected) = desktop(custom, keys);
        assert_eq!(body["profile"].as_object().unwrap().len(), count);
        let response = s.app(Method::POST, DESKTOP, Some(body), &token).await;
        assert_eq!(response.status(), 200);
        assert!(!json(response).await.to_string().contains("synthetic"));
        assert_eq!(event(&mut events).await.unwrap(), EVENT);
        let mut resolved = expected.clone();
        if keys {
            resolved["tmdbApiKey"] = json!("synthetic-key");
            resolved["mdblistApiKey"] = json!("synthetic-key");
        }
        assert_eq!(get(&s, peer, RESOLVED).await, resolved);
        assert_eq!(get(&s, peer, SETTINGS).await["desktop"], expected);
        last = expected;
    }
    assert_eq!(last.as_object().unwrap().len(), 396);
    assert!(timeout(Duration::from_millis(50), theirs.frame()).await.is_err());
    assert_eq!(s.app(Method::GET, RESOLVED, None, &other).await.status(), 404);
    drop((events, theirs));
    let saved = saved_after_restart(&s, peer).await;
    assert_eq!(Value::Object(saved.settings.desktop), last);
}

#[tokio::test]
async fn mixed_profile_drops_excluded_fields_even_in_keys_and_inner_json() {
    let s = keyed_server().await;
    let (token, _) = s.sign_in().await;
    let (mut body, mut expected) = desktop(true, true);
    let p = &mut body["profile"];
    for line in INVENTORY.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(name) = row["name"].as_str()
            && row["scope"] != "ordinary"
        {
            p[name] = json!("synthetic");
        }
    }
    p["unknown"] = json!({"accessToken":"synthetic"});
    p["seerrRows"] = json!({"rowOrder":["trending"],"apiKey":"synthetic","popularMovies":true});
    expected["seerrRows"] = json!({"rowOrder":["trending"]});
    p["homeRowTypes"] = json!(
        r#"{"all":{"type":"modern","token":"synthetic"},"pluginDynamic:custom:synthetic":{"type":"classic"},"builtin:synthetic":{"type":"classic"}}"#
    );
    expected["homeRowTypes"] = json!(r#"{"all":{"type":"modern"}}"#);
    p["mediaBarExternalLists"] = json!(["synthetic", "imdb_top_250_movies"]);
    expected["mediaBarExternalLists"] = json!(["imdb_top_250_movies"]);
    p["homeSections"][0]["pluginDisplayText"] = json!("synthetic");
    p["homeSections"].as_array_mut().unwrap().push(json!({
        "kind":"pluginDynamic","type":"none","enabled":true,"order":55,"serverId":"custom",
        "pluginSource":"custom","pluginSection":"custom_row_123","pluginDisplayText":"synthetic",
        "pluginAdditionalData":r#"{"source":"tmdb","type":"user_list","params":{"id":"123","token":"synthetic"}}"#
    }));
    p["homeRowOrder"].as_array_mut().unwrap().push(json!("none"));
    let mut events = stream(&s, &token).await;
    let answer = s.app(Method::POST, DESKTOP, Some(body), &token).await;
    assert_eq!(answer.status(), 200);
    assert!(!json(answer).await.to_string().contains("synthetic"));
    assert_eq!(event(&mut events).await.unwrap(), EVENT);
    let mut resolved = expected.clone();
    resolved["tmdbApiKey"] = json!("synthetic");
    resolved["mdblistApiKey"] = json!("synthetic");
    assert_eq!(get(&s, &token, RESOLVED).await, resolved);
    assert_eq!(get(&s, &token, SETTINGS).await["desktop"], expected);
    let raw: String =
        sqlx::query_scalar("SELECT settings FROM moonbase_settings").fetch_one(s.db.read()).await.unwrap();
    assert!(!raw.contains("synthetic"));
    assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()["desktop"], expected);
}

#[tokio::test]
async fn partial_layout_writes_preserve_other_devices_and_reset_restores_inheritance() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let global = json!({"visualTheme":"glass","mediaBarMode":"gallery","mediaBarEnabled":true,
        "homeSections":[{"type":"resume","enabled":true,"order":0}],"homeRowOrder":["resume"],
        "seerrRows":{"rowOrder":["studios"]},"subtitlesTextSize":22.0});
    let tv = json!({"mediaBarMode":"off","mediaBarEnabled":false,"previewVolume":0});
    save(&s, &token, json!({"settings":{"global":global,"tv":tv}})).await;
    let left = json!({"settings":{"desktop":{"homeRowOrder":["nextup"],"mediaBarEnabled":false}}});
    let right = json!({"settings":{"desktop":{"subtitlesTextSize":26.0,"hiddenDetailButtonsDesktop":[]}}});
    tokio::join!(save(&s, &token, left), save(&s, &token, right));
    let expected = json!({"visualTheme":"glass","mediaBarEnabled":false,"mediaBarMode":"off",
        "homeRowOrder":["nextup"],"subtitlesTextSize":26.0,"hiddenDetailButtonsDesktop":[],
        "seerrRows":{"rowOrder":["studios"]}});
    assert_eq!(get(&s, &token, RESOLVED).await, expected);
    let ignored = json!({"profile":{"homeSections":[{"type":"none","kind":"pluginDynamic"}],
        "homeRowOrder":[],"seerrRows":{"token":"synthetic"},"mediaBarExternalLists":["synthetic"],"mediaBarEnabled":false}});
    assert_eq!(s.app(Method::POST, DESKTOP, Some(ignored), &token).await.status(), 200);
    assert_eq!(get(&s, &token, RESOLVED).await, expected);
    save(
        &s,
        &token,
        json!({"settings":{"desktop":{"homeSections":[],"homeRowOrder":["none"],"mediaBarEnabled":false}}}),
    )
    .await;
    assert_eq!(get(&s, &token, RESOLVED).await, expected);
    let rows = json!([{"type":"genres","order":4,"enabled":true},{"type":"nextup","order":4,"enabled":true},
                    {"type":"resume","order":0,"enabled":false}]);
    save(&s, &token, json!({"settings":{"desktop":{"homeSections":rows,"homeRowOrder":["resume"]}}})).await;
    let next = get(&s, &token, RESOLVED).await;
    assert_eq!(next["homeRowOrder"], json!(["genres", "nextup"]));
    assert_eq!(next["homeSections"][0], json!({"type":"resume","order":0,"enabled":false}));
    save(&s, &token, json!({"settings":{"desktop":{"homeRowOrder":["genres"]}}})).await;
    assert!(get(&s, &token, RESOLVED).await.get("homeSections").is_none());
    save(&s, &token, json!({"settings":{"desktop":{"homeSections":[],"homeRowOrder":["resume"]}}})).await;
    let fallback = get(&s, &token, RESOLVED).await;
    assert_eq!(fallback["homeRowOrder"], json!(["resume"]));
    assert!(fallback.get("homeSections").is_none());
    assert_eq!(s.app(Method::DELETE, DESKTOP, None, &token).await.status(), 200);
    assert_eq!(get(&s, &token, RESOLVED).await, global);
    assert_eq!(get(&s, &token, SETTINGS).await["tv"], tv);
    save(&s, &token, json!({"mergeMode":"replace","settings":{"mobile":{"subtitlesFont":"Inter"}}})).await;
    assert_eq!(s.app(Method::GET, RESOLVED, None, &token).await.status(), 404);
    assert!(get(&s, &token, SETTINGS).await.get("tv").is_none());
    assert_eq!(s.app(Method::DELETE, SETTINGS, None, &token).await.status(), 200);
    assert_eq!(s.app(Method::GET, SETTINGS, None, &token).await.status(), 404);
    // An already queued full snapshot can still pin old values after reset.
    let (body, old) = desktop(true, false);
    assert_eq!(s.app(Method::POST, DESKTOP, Some(body), &token).await.status(), 200);
    assert_eq!(get(&s, &token, RESOLVED).await, old);
}

#[tokio::test]
async fn catalog_filters_follow_current_profile_access_on_both_reads_and_writes() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (guest, theirs) = guest_sign_in(&s, &user).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1,'genre','Drama'),(?1,'studio','Example')")
        .bind(s.work)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let library = s.catalog.libraries().await.unwrap()[0].id.simple().to_string();
    let studio = get(&s, &theirs, "/Studios").await["Items"][0]["Id"].clone();
    let path = format!("/Collections?name=Example&ids={}", s.id());
    let collection = json(s.app(Method::POST, &path, None, &token).await).await["Id"].clone();
    let mut profile = json!({"mediaBarLibraryIds":[library],"calendarLibraryIds":[library],"screensaverLibraryIds":[library],
        "mediaBarCollectionIds":[collection],"screensaverCollectionIds":[collection],"studiosRowSelectedIds":studio,
        "mediaBarExcludedGenres":["Drama"],"screensaverExcludedGenres":["Drama"]});
    let expected = profile.clone();
    profile["mediaBarLibraryIds"] = json!([library, library]);
    profile["studiosRowSelectedIds"] = json!(format!("{0},{0}", studio.as_str().unwrap()));
    let body = json!({"profile":profile});
    assert_eq!(s.app(Method::POST, DESKTOP, Some(body.clone()), &theirs).await.status(), 200);
    assert_eq!(get(&s, &theirs, RESOLVED).await, expected);
    for bad in [
        json!({"mediaBarCollectionIds":[library]}),
        json!({"calendarLibraryIds":[collection]}),
        json!({"screensaverExcludedGenres":["synthetic"]}),
        json!({"studiosRowSelectedIds":library}),
    ] {
        assert_eq!(s.app(Method::POST, DESKTOP, Some(json!({"profile":bad})), &theirs).await.status(), 400);
    }
    s.limits.set(guest, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await.unwrap();
    let hidden = get(&s, &theirs, RESOLVED).await;
    assert_eq!(get(&s, &theirs, SETTINGS).await["desktop"], hidden);
    for (name, value) in hidden.as_object().unwrap() {
        assert_eq!(value, &if name == "studiosRowSelectedIds" { json!("") } else { json!([]) });
    }
    assert_eq!(s.app(Method::POST, DESKTOP, Some(body), &theirs).await.status(), 400);
    save(&s, &theirs, json!({"settings":{"tv":{"use24HourClock":false}}})).await;
    s.limits.set(guest, limits::Limits::default()).await.unwrap();
    assert_eq!(get(&s, &theirs, RESOLVED).await, expected);
}

#[tokio::test]
async fn invalid_supported_values_and_failed_commits_never_change_a_layer_or_send_events() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let saved = json!({"global":{"subtitlesFont":"Ubuntu"},"tv":{"visualTheme":"glass"}});
    save(&s, &token, json!({"settings":saved})).await;
    let before = get(&s, &token, SETTINGS).await;
    let mut events = stream(&s, &token).await;
    for invalid in [
        json!({"previewVolume":101}),
        json!({"sinceYouWatchedNumRows":0}),
        json!({"mediaBarItemCount":7}),
        json!({"subtitlesTextColor":"#ffffff"}),
        json!({"subtitlesFont":"synthetic"}),
        json!({"subtitlesTextSize":500}),
        json!({"nextUpTimeout":1.5}),
        json!({"detailsScreenBlur":"01"}),
        json!({"defaultAudioLanguage":"synthetic"}),
        json!({"defaultSubtitleLanguage":"zzz"}),
        json!({"fallbackSubtitleLanguage":" en"}),
        json!({"visualTheme":null}),
        json!({"customThemeId":"synthetic"}),
        json!({"mediaBarExternalLists":[{"id":"synthetic"}]}),
        json!({"mdblistRatingSources":["unknown"]}),
        json!({"mediaBarNewReleaseKinds":"newMovie,newMovie"}),
        json!({"homeRowImageTypes":"resume:thumb"}),
        json!({"mediaSegmentActions":"intro:skip,outro:synthetic"}),
        json!({"mediaSegmentActions":"intro:skip,intro:nothing"}),
        json!({"hiddenDetailButtonsTv":["watchWithGroup,download"]}),
        json!({"homeRowOrder":["nextup","nextup"]}),
        json!({"homeSections":[{"type":"nextup","enabled":true,"order":1024}]}),
        json!({"homeSections":[{"type":"nextup","enabled":0,"order":0}]}),
        json!({"seerrRows":{"rowOrder":[false]}}),
        json!({"seerrRows":{"rowOrder":["studios","studios"]}}),
        json!({"homeRowTypes":r#"{"all":{"type":"classic","type":"modern"}}"#}),
        json!({"homeRowTypes":r#"{"all":{"type":"modern","details":"synthetic"}}"#}),
        json!({"homeRowTypes":r#"{"all":{"type":"modern"},"builtin:genres":{"type":"","imageType":"bad"}}"#}),
        json!({"homeRowTypes":" ".repeat(16*1024+1)}),
        json!({"homeRowOrder":vec!["none";129]}),
        json!({"calendarLibraryIds":vec![s.id();129]}),
        json!({"mediaBarExcludedGenres":vec!["Drama";65]}),
    ] {
        let body = json!({"settings":{"global":{"visualTheme":"moonfin"},"mobile":invalid}});
        let response = s.app(Method::POST, SETTINGS, Some(body), &token).await;
        assert_eq!(response.status(), 400, "{invalid}");
        assert!(bytes(response).await.is_empty());
    }
    for raw in [
        r#"{"profile":{"visualTheme":"glass","unknown":{"x":1,"\u0078":2}}}"#,
        r#"{"profile":{"visualTheme":"glass","unknown":[[[[[[[]]]]]]]}}"#,
        r#"{"profile":{"visualTheme":"glass","visualTheme":"moonfin"}}"#,
        r#"{"mergeMode":"replace","profile":{"visualTheme":"glass"}}"#,
        r#"{"profile":{"visualTheme":"glass"}}{}"#,
    ] {
        let request = Request::post(DESKTOP)
            .header("x-emby-token", &token)
            .header("content-type", "application/json")
            .body(Body::from(raw))
            .unwrap();
        assert_eq!(s.router.clone().oneshot(request).await.unwrap().status(), 400);
    }
    let unsupported =
        json!({"mergeMode":"replace","settings":{"tv":{"use24HourClock":true},"mobile":{"tmdbApiKey":"synthetic"}}});
    assert_eq!(s.app(Method::POST, SETTINGS, Some(unsupported), &token).await.status(), 400);
    let mut tx = s.db.write().await.unwrap();
    sqlx::raw_sql(
        "CREATE TRIGGER fail_save BEFORE UPDATE ON moonbase_settings BEGIN SELECT RAISE(ABORT, 'test'); END;",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let response = s.app(Method::POST, DESKTOP, Some(json!({"profile":{"previewVolume":0}})), &token).await;
    assert_eq!(response.status(), 500);
    assert_eq!(get(&s, &token, SETTINGS).await, before);
    assert!(timeout(Duration::from_millis(50), events.frame()).await.is_err());
}

#[tokio::test]
async fn upgrade_preserves_all_eight_switches_and_absence() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("before.db")).await.unwrap();
    let mut tx = db.write().await.unwrap();
    for sql in [
        "CREATE TABLE profiles (id BLOB PRIMARY KEY); INSERT INTO profiles VALUES (x'01'), (x'02');",
        include_str!("../../../../../db/migrations/20270705000000_accounts_moonbase.sql"),
        "INSERT INTO moonbase_settings VALUES (x'01',123,1,0,0,1,1,1,0,0),(x'02',456,NULL,0,NULL,NULL,1,NULL,NULL,NULL);",
        include_str!("../../../../../db/migrations/20270707000000_accounts_moonbase_preferences.sql"),
        include_str!("../../../../../db/migrations/20270708000000_accounts_moonbase_keys.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
    }
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT updated,settings FROM moonbase_settings ORDER BY updated")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!((rows[0].0, rows[1].0), (123, 456));
    assert_eq!(
        serde_json::from_str::<Value>(&rows[0].1).unwrap(),
        json!({
        "global":{"use24HourClock":true,"autoplayNextEpisode":false},
        "desktop":{"use24HourClock":false,"autoplayNextEpisode":true},
        "mobile":{"use24HourClock":true,"autoplayNextEpisode":true},
        "tv":{"use24HourClock":false,"autoplayNextEpisode":false}})
    );
    assert_eq!(
        serde_json::from_str::<Value>(&rows[1].1).unwrap(),
        json!({
        "global":{"autoplayNextEpisode":false},"desktop":{},"mobile":{"use24HourClock":true},"tv":{}})
    );
    sqlx::query("DELETE FROM profiles").execute(&mut *tx).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM moonbase_settings").fetch_one(&mut *tx).await.unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn a_replaced_credential_cannot_finish_a_full_upload() {
    let s = server().await;
    let made = json(s.web(Method::POST, "/api/v1/account/app-passwords", Some(json!({"name":"Player"}))).await).await;
    let password = made["password"].as_str().unwrap();
    let first = json(s.home_assistant_signs_in(password).await).await;
    let token = first["AccessToken"].as_str().unwrap();
    save(&s, token, json!({"settings":{"desktop":{"visualTheme":"glass"}}})).await;
    let (started, reading) = tokio::sync::oneshot::channel();
    let (finish, end) = tokio::sync::oneshot::channel();
    let body = futures_util::stream::once(async move {
        started.send(()).unwrap();
        end.await.unwrap();
        Ok::<_, std::io::Error>(bytes::Bytes::from(desktop(true, true).0.to_string()))
    });
    let request = Request::post(DESKTOP)
        .header("x-emby-token", token)
        .header("content-type", "application/json")
        .body(Body::from_stream(body))
        .unwrap();
    let saving = tokio::spawn(s.router.clone().oneshot(request));
    reading.await.unwrap();
    let second = json(s.home_assistant_signs_in(password).await).await;
    finish.send(()).unwrap();
    assert_eq!(saving.await.unwrap().unwrap().status(), 401);
    assert_eq!(get(&s, second["AccessToken"].as_str().unwrap(), RESOLVED).await, json!({"visualTheme":"glass"}));
}

#[tokio::test]
async fn the_size_limit_applies_to_the_merged_layer_before_any_device_changes() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    // These catalog names expand when JSON-escaped. Each patch fits alone.
    let genres: Vec<_> = (0..64).map(|n| format!("{}{n}", "\"".repeat(125))).collect();
    let mut tx = s.db.write().await.unwrap();
    for name in &genres {
        sqlx::query("INSERT INTO work_tags (work_id,kind,value) VALUES (?1,'genre',?2)")
            .bind(s.work)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let (mut upload, _) = desktop(true, false);
    let mut styles = json!({"all":{"type":"modern"}});
    for row in upload["profile"]["homeSections"].as_array().unwrap() {
        let key = format!("builtin:{}", row["type"].as_str().unwrap());
        styles[key] = json!({"type":"carousel","details":false,"imageType":"banner"});
    }
    upload["profile"]["homeRowTypes"] = json!(styles.to_string());
    upload["profile"]["mediaBarExcludedGenres"] = json!(genres);
    assert_eq!(s.app(Method::POST, DESKTOP, Some(upload), &token).await.status(), 200);
    let before = get(&s, &token, SETTINGS).await;
    let mut oversized = before["desktop"].clone();
    oversized["screensaverExcludedGenres"] = json!(genres);
    assert!(oversized.to_string().len() > 48 * 1024);
    let update = json!({"settings":{"global":{"previewVolume":1},"desktop":{"screensaverExcludedGenres":genres}}});
    assert!(update.to_string().len() < 48 * 1024);
    assert_eq!(s.app(Method::POST, SETTINGS, Some(update), &token).await.status(), 400);
    assert_eq!(get(&s, &token, SETTINGS).await, before);
}

#[tokio::test]
async fn non_default_choices_round_trip_without_changing_bosh_playback() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let path = format!("/Users/{user}");
    let before = get(&s, &token, &path).await["Configuration"].clone();
    assert!(before.is_object());
    let choices = json!({
        "defaultAudioLanguage":"jpn","fallbackSubtitleLanguage":"eng","languageOverride":"pt-BR",
        "subtitlesTextColor":"#AA123456","subtitlesTextWeight":700,"subtitlesOffsetPosition":0.2,
        "mediaSegmentActions":"intro:skip,recap:doNothing,preview:nothing,outro:askToSkip","mediaBarNewReleaseKinds":"newMovie,newSeason",
        "mediaBarItemCount":25,"mediaBarMode":"banner","mediaBarEnabled":true,"focusColor":"",
        "mdblistRatingSources":["metacriticUser","myAnimeList","rogerEbert","aniList"],
        "bottomNavbarTabs":["genres","liveTv"],"detailButtonOrderDesktop":["watched","restart"],
        "homeRowImageTypes":"genres:poster,nextup:thumb","hiddenDetailMetadataTv":["year","status"],
        "hiddenDetailSectionsMobile":["crew"],"hiddenOsdButtonsTv":["castControls"],
        "autoplayNextEpisode":false,"skipForwardLength":45000,"detailsScreenBlur":"0","previewVolume":0
    });
    let mut input = choices.clone();
    input["mediaBarEnabled"] = json!(false);
    save(&s, &token, json!({"settings":{"global":input}})).await;
    assert_eq!(get(&s, &token, RESOLVED).await, choices);
    assert_eq!(get(&s, &token, &path).await["Configuration"], before);
}

#[tokio::test]
async fn device_only_envelopes_round_trip_with_language_codes_seeded_by_the_server() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let (mut upload, mut expected) = desktop(false, false);
    for (name, code) in [
        ("defaultAudioLanguage", "fre"),
        ("defaultSubtitleLanguage", "ger"),
        ("fallbackAudioLanguage", "deu"),
        ("fallbackSubtitleLanguage", "fra"),
    ] {
        upload["profile"][name] = json!(code);
        expected[name] = json!(code);
    }
    assert_eq!(s.app(Method::POST, DESKTOP, Some(upload), &token).await.status(), 200);
    let envelope = get(&s, &token, SETTINGS).await;
    assert_eq!(envelope["global"], json!({}));
    assert_eq!(envelope["desktop"], expected);
    save(&s, &token, json!({"settings":{"global":{"use24HourClock":true}}})).await;
    save(&s, &token, json!({"mergeMode":"replace","settings":envelope})).await;
    assert_eq!(get(&s, &token, SETTINGS).await, envelope);
    let empty = json!({"mergeMode":"replace","settings":{"global":{},"tv":{}}});
    assert_eq!(s.app(Method::POST, SETTINGS, Some(empty), &token).await.status(), 400);
    assert_eq!(get(&s, &token, RESOLVED).await, expected);
}
