use super::*;

const RESOLVED: &str = "/Moonfin/Settings/Resolved/desktop";

fn custom(section: &str, data: &str) -> Value {
    json!({"kind":"pluginDynamic","type":"none","serverId":"custom","pluginSource":"custom",
        "pluginSection":section,"pluginDisplayText":"synthetic private label","pluginAdditionalData":data,
        "order":0,"enabled":true})
}

#[tokio::test]
async fn only_accepted_lists_and_collections_reach_home_styles_and_the_media_bar() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let data = r#"{"source":"tmdb","type":"user_list","params":{"id":"123456789012345678"},"sort_by":"rating","sort_order":"desc","show_user_ratings":false,"token":"synthetic"}"#;
    let second = r#"{"source":"tmdb","type":"movie_collection","params":{"id":"14"}}"#;
    let invalid = r#"{"source":"tmdb","type":"user_list","params":{"id":"3","token":"synthetic"}}"#;
    let style = |id, data| format!("pluginDynamic:custom:custom:custom_row_{id}:{data}");
    let styles = json!({"all":{"type":"modern"},(style(1,data)):{"type":"classic","secret":"synthetic"},
        (style(2,data)):{"type":"modern"},(style(3,invalid)):{"type":"classic"}});
    let global = json!({
        "homeSections":[custom("custom_row_1",data),{"type":"resume","enabled":true,"order":1},
            custom("custom_row_2",second),custom("custom_row_3",invalid)],
        "homeRowOrder":["none","none","none","resume"],
        "homeRowTypes":styles.to_string(),
        "mediaBarExternalLists":["custom_row_1","tmdb_popular_tv","custom_row_2","custom_row_3","custom_row_999"]
    });
    save(&s, &token, json!({"settings":{"global":global}})).await;
    let read = || s.app(Method::GET, RESOLVED, None, &token);
    let got = json(read().await).await;
    assert!(!got.to_string().contains("synthetic"));
    assert_eq!(got["homeRowOrder"], json!(["none", "none", "resume"]));
    assert_eq!(got["homeSections"][0]["pluginDisplayText"], "TMDB list 123456789012345678");
    assert_eq!(got["homeSections"][1]["pluginDisplayText"], "TMDB collection 14");
    assert_eq!(got["homeSections"][1]["order"], 1);
    let data = got["homeSections"][0]["pluginAdditionalData"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(data).unwrap();
    assert_eq!(
        parsed,
        json!({"source":"tmdb","type":"user_list","params":{"id":"123456789012345678"},
        "sort_by":"rating","sort_order":"desc","show_user_ratings":false})
    );
    let styles: Value = serde_json::from_str(got["homeRowTypes"].as_str().unwrap()).unwrap();
    assert_eq!(styles, json!({"all":{"type":"modern"},(style(1,data)):{"type":"classic"}}));
    assert_eq!(got["mediaBarExternalLists"], json!(["custom_row_1", "tmdb_popular_tv", "custom_row_2"]));
    let envelope = json(s.app(Method::GET, SETTINGS, None, &token).await).await;
    assert_eq!(envelope["global"], got);
    save(&s, &token, json!({"settings":{"global":{"homeRowOrder":["resume"]}}})).await;
    let changed = json(read().await).await;
    assert_eq!(changed["mediaBarExternalLists"], json!(["tmdb_popular_tv"]));
    assert!(!changed.to_string().contains("custom_row"));
}

#[tokio::test]
async fn bad_definitions_do_not_replace_a_saved_layout() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    save(&s, &token, json!({"settings":{"global":{"homeRowOrder":["resume"]}}})).await;
    let mut rows = Vec::new();
    for raw in [
        r#"{"source":"tmdb","type":"movie_collection","params":{"id":"../1"}}"#,
        r#"{"source":"tmdb","type":"user_list","params":{"id":"1","id":"2"}}"#,
        r#"{"source":"tmdb","type":"user_list","params":{"id":"2"},"sort_order":"secret"}"#,
        r#"{"source":"tmdb","type":"user_list","params":{"id":"2"},"show_user_ratings":1}"#,
        r#"{"source":"letterboxd","type":"user_diary","params":{"user":"secret"}}"#,
        &"x".repeat(2049),
    ] {
        rows.push(custom("custom_row_123", raw));
    }
    let valid = r#"{"source":"tmdb","type":"user_list","params":{"id":"1"}}"#;
    for (key, value) in [
        ("type", "resume"),
        ("pluginSection", "custom_row_12345678901234567890"),
        ("serverId", "private"),
        ("pluginSource", "server"),
    ] {
        let mut row = custom("custom_row_123", valid);
        row[key] = json!(value);
        rows.push(row);
    }
    save(
        &s,
        &token,
        json!({"settings":{"global":{"homeSections":rows,"homeRowOrder":["none"],"use24HourClock":true}}}),
    )
    .await;
    let current = json(s.app(Method::GET, RESOLVED, None, &token).await).await;
    assert_eq!(current, json!({"homeRowOrder":["resume"],"use24HourClock":true}));
    let row = custom("custom_row_123", valid);
    let duplicate = json!({"settings":{"global":{"homeSections":[row,row]}}});
    assert_eq!(s.app(Method::POST, SETTINGS, Some(duplicate), &token).await.status(), 400);
    assert_eq!(json(s.app(Method::GET, RESOLVED, None, &token).await).await, current);
}

#[tokio::test]
async fn partial_styles_and_media_bar_follow_the_saved_or_inherited_layout() {
    let s = keyed_server().await;
    let (token, _) = s.sign_in().await;
    let data = r#"{"source":"tmdb","type":"user_list","params":{"id":"17"}}"#;
    let global = json!({"homeSections":[custom("custom_row_7",data)]});
    save(&s, &token, json!({"settings":{"global":global}})).await;
    let key = format!("pluginDynamic:custom:custom:custom_row_7:{data}");
    let styles = json!({"all":{"type":"modern"},(key):{"type":"classic"}});
    let patch = json!({"homeRowTypes":styles.to_string(),"mediaBarExternalLists":["custom_row_7"]});
    let mut desktop = patch.clone();
    desktop["tmdbApiKey"] = json!("synthetic-desktop");
    save(&s, &token, json!({"settings":{"global":patch,"desktop":desktop}})).await;

    let raw = || s.app(Method::GET, SETTINGS, None, &token);
    let read = || s.app(Method::GET, RESOLVED, None, &token);
    let envelope = json(raw().await).await;
    for layer in [&envelope["global"], &envelope["desktop"], &json(read().await).await] {
        assert!(layer["homeRowTypes"].as_str().unwrap().contains("custom_row_7"));
        assert_eq!(layer["mediaBarExternalLists"], patch["mediaBarExternalLists"]);
    }
    let path = "/Moonfin/Settings/Profile/desktop";
    assert!(!envelope.to_string().contains("synthetic-desktop"));
    let invalid = json!({"mediaBarExternalLists":["custom_row_99"],"tmdbApiKey":"synthetic-replacement"});
    let replace = json!({"mergeMode":"replace","settings":{"desktop":invalid}});
    assert_eq!(s.app(Method::POST, SETTINGS, Some(replace), &token).await.status(), 400);
    let orphan = json!({"profile":invalid});
    assert_eq!(s.app(Method::POST, path, Some(orphan), &token).await.status(), 400);
    assert_eq!(json(raw().await).await, envelope);
    assert_eq!(json(read().await).await["tmdbApiKey"], "synthetic-desktop");

    let legacy = json!({"profile":{"homeRowOrder":["resume"]}});
    assert_eq!(s.app(Method::POST, path, Some(legacy), &token).await.status(), 200);
    assert!(!json(raw().await).await["desktop"].to_string().contains("custom_row"));
    assert!(!json(read().await).await.to_string().contains("custom_row"));

    assert_eq!(s.app(Method::DELETE, path, None, &token).await.status(), 200);
    assert_eq!(json(read().await).await, envelope["global"]);
    let changed = custom("custom_row_7", &data.replace("17", "18"));
    save(&s, &token, json!({"settings":{"global":{"homeSections":[changed]}}})).await;
    let got = json(read().await).await;
    assert_eq!(got["mediaBarExternalLists"], patch["mediaBarExternalLists"]);
    assert!(!got["homeRowTypes"].as_str().unwrap().contains("custom_row"));
    assert_eq!(json(raw().await).await["global"], got);

    let replacement = json!({"homeRowTypes":styles.to_string()});
    save(&s, &token, json!({"mergeMode":"replace","settings":{"desktop":replacement}})).await;
    assert!(!json(raw().await).await.to_string().contains("custom_row"));
    assert!(!json(read().await).await.to_string().contains("custom_row"));
}
