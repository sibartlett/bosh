//! Request binding and item visibility on both forms of a Jellyfin route.

use bytes::Buf;

use super::*;

async fn problem(response: Response, status: StatusCode, fields: &[&str]) -> Value {
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    let body = json(response).await;
    assert_eq!(body["status"], status.as_u16());
    assert!(body["title"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(body["type"].as_str().unwrap().starts_with("https://tools.ietf.org/html/rfc9110#"));
    assert!(!body.to_string().contains("private"));
    assert!(body.get("traceId").is_none());
    if fields.is_empty() {
        assert!(body.get("errors").is_none());
    } else {
        assert_eq!(body["errors"].as_object().unwrap().len(), fields.len());
        for field in fields {
            assert!(body["errors"][field][0].as_str().is_some_and(|s| !s.is_empty()), "{body}");
        }
    }
    body
}

#[tokio::test]
async fn bitrate_tests_distinguish_an_omitted_size_from_an_invalid_one() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let test = async |query: &str| s.app(Method::GET, &format!("/Playback/BitrateTest{query}"), None, &token).await;
    for query in [
        "?size",
        "?size=",
        "?size=%20",
        "?size=0",
        "?size=-1",
        "?size=1.5",
        "?size=private",
        "?size=100000001",
        "?size=18446744073709551616",
        "?size=0&size=1",
    ] {
        problem(test(query).await, StatusCode::BAD_REQUEST, &["size"]).await;
    }
    for (query, size) in [("", 102_400), ("?SiZe=100", 100), ("?size=%2B1&size=0", 1), ("?size=10000001", 10_000_000)] {
        let response = test(query).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-length"], size.to_string());
        assert_eq!(response.into_body().collect().await.unwrap().aggregate().remaining(), size);
    }
    let anonymous = s.send(Method::GET, "/Playback/BitrateTest?size=0", None, &[]).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_list_parameters_bound_by_the_route_are_checked() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let get = async |uri: &str| s.app(Method::GET, uri, None, &token).await;
    let similar = format!("/Items/{}/Similar", s.id());
    let old = format!("/Users/{user}/Items");
    for route in [
        &similar,
        "/Persons",
        "/Genres",
        "/Studios",
        "/Artists",
        "/Artists/AlbumArtists",
        "/Items",
        &old,
        "/UserItems/Resume",
        &format!("{old}/Resume"),
        "/Items/Latest",
        &format!("{old}/Latest"),
        "/LiveTv/Channels",
        "/LiveTv/Programs",
        "/LiveTv/Recordings",
        "/Shows/NextUp",
        "/Shows/Upcoming",
    ] {
        problem(get(&format!("{route}?LiMiT=private")).await, StatusCode::BAD_REQUEST, &["limit"]).await;
        assert_eq!(get(&format!("{route}?limit=1&Unknown=private")).await.status(), StatusCode::OK, "{route}");
    }
    for route in ["/Items", &old, "/Artists", "/Artists/AlbumArtists"] {
        for start in ["private", "-2147483649", "2147483648"] {
            let uri = format!("{route}?IncludeItemTypes=Movie&StartIndex={start}");
            problem(get(&uri).await, StatusCode::BAD_REQUEST, &["startIndex"]).await;
        }
    }
    for route in ["/Items", &old, "/Items/Latest", &format!("{old}/Latest")] {
        problem(get(&format!("{route}?Recursive=true&IsPlayed=maybe")).await, StatusCode::BAD_REQUEST, &["isPlayed"])
            .await;
        problem(
            get(&format!("{route}?limit=2147483648&IsPlayed=1")).await,
            StatusCode::BAD_REQUEST,
            &["limit", "isPlayed"],
        )
        .await;
        let blank = get(&format!("{route}?limit=")).await;
        if route.ends_with("/Latest") {
            problem(blank, StatusCode::BAD_REQUEST, &["limit"]).await;
        } else {
            assert_eq!(blank.status(), StatusCode::OK);
        }
        assert_eq!(get(&format!("{route}?IsPlayed=False")).await.status(), StatusCode::OK);
    }
    for route in [format!("/Items/{}", s.id()), format!("{old}/{}", s.id()), "/UserViews".into()] {
        assert_eq!(get(&format!("{route}?limit=private&IsPlayed=maybe")).await.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn item_routes_distinguish_empty_results_from_missing_items_and_keep_hidden_items_private() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let get = async |uri: &str| s.app(Method::GET, uri, None, &token).await;
    let id = s.id();
    let page = json!({"Items":[],"TotalRecordCount":0,"StartIndex":0});
    let theme = |owner: String| json!({"OwnerId":owner,"Items":[],"TotalRecordCount":0,"StartIndex":0});
    let themes = json!({
        "ThemeVideosResult":theme(id.clone()),
        "ThemeSongsResult":theme(id.clone()),
        "SoundtrackSongsResult":theme("0".repeat(32)),
    });
    let mut hidden = Vec::new();
    for prefix in ["/Items".to_owned(), format!("/Users/{user}/Items")] {
        for suffix in ["", "/SpecialFeatures", "/LocalTrailers", "/Intros", "/ThemeMedia", "/Ancestors"] {
            if prefix != "/Items" && matches!(suffix, "/ThemeMedia" | "/Ancestors") {
                continue;
            }
            let path = |item: &str| format!("{prefix}/{item}{suffix}");
            let visible = get(&path(&id)).await;
            assert_eq!(visible.status(), StatusCode::OK, "{prefix}{suffix}");
            let body = json(visible).await;
            match suffix {
                "" => assert_eq!(body["Id"], id),
                "/Ancestors" => assert_eq!(body[0]["Type"], "CollectionFolder"),
                "/ThemeMedia" => assert_eq!(body, themes),
                "/Intros" => assert_eq!(body, page),
                _ => assert_eq!(body, json!([])),
            }
            problem(get(&path("private")).await, StatusCode::BAD_REQUEST, &["itemId"]).await;
            let missing = problem(get(&path(&"f".repeat(32))).await, StatusCode::NOT_FOUND, &[]).await;
            hidden.push((path(&id), missing));
            let other = "1".repeat(32);
            assert_eq!(get(&format!("{}?userId={other}", path(&id))).await.status(), StatusCode::NOT_FOUND);
            if prefix != "/Items" {
                assert_eq!(get(&path(&id).replace(&user, &other)).await.status(), StatusCode::NOT_FOUND);
            }
        }
    }
    s.limit(&user, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await;
    for (path, missing) in hidden {
        assert_eq!(problem(get(&path).await, StatusCode::NOT_FOUND, &[]).await, missing, "{path}");
    }
}

#[tokio::test]
async fn invalid_json_fields_leave_all_item_data_unchanged() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    for (path, mark) in [
        (format!("/UserItems/{}/UserData", s.id()), format!("/UserPlayedItems/{}", s.id())),
        (format!("/Users/{user}/Items/{}/UserData", s.id()), format!("/Users/{user}/PlayedItems/{}", s.id())),
    ] {
        let write = async |body| s.app(Method::POST, &path, Some(body), &token).await;
        let read = async || json(s.app(Method::GET, &path, None, &token).await).await;
        let marked = s.app(Method::POST, &format!("{mark}?datePlayed=20240506123456"), None, &token).await;
        assert_eq!(json(marked).await["LastPlayedDate"], "2024-05-06T12:34:56.0000000Z");
        let data = json!({"played":false,"LastPlayedDate":"1969-12-31T23:59:59.9999999Z",
            "PlayCount":"-1","PlaybackPositionTicks":-1,"IsFavorite":false,"Rating":10});
        let before = json(write(data).await).await;
        assert_eq!(before["LastPlayedDate"], "1969-12-31T23:59:59.9999999Z");
        assert_eq!(before["PlayCount"], -1);
        assert_eq!(before["PlaybackPositionTicks"], -1);
        assert_eq!(before["Rating"], 10.0);
        for bad in [
            json!({"PlayCount":6,"Played":"true"}),
            json!({"PlayCount":6,"isFavorite":"false"}),
            json!({"PlayCount":6,"Likes":"true"}),
            json!({"PlayCount":6,"Played":true,"played":"false"}),
            json!({"PlayCount":6,"PlayedPercentage":"private"}),
            json!({"PlayCount":6,"LastPlayedDate":"20240506123456"}),
            json!({"PlayCount":6,"LastPlayedDate":"2024-05-06 12:34:56"}),
            json!({"PlayCount":6,"LastPlayedDate":"private"}),
            json!({"PlayCount":2147483648_i64,"Played":true}),
            json!([]),
        ] {
            problem(write(bad).await, StatusCode::BAD_REQUEST, &["$", "userDataDto"]).await;
            assert_eq!(read().await, before);
        }
        for (bad, field) in
            [(json!({"PlayCount":6,"ItemId":[]}), "$.ItemId"), (json!({"PlayCount":6,"Key":{}}), "$.Key")]
        {
            problem(write(bad).await, StatusCode::BAD_REQUEST, &[field, "userDataDto"]).await;
            assert_eq!(read().await, before);
        }
        for rating in [-1, 11] {
            let rejected = write(json!({"PlayCount":6,"Rating":rating})).await;
            assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
            assert_eq!(rejected.headers()[header::CONTENT_TYPE], "text/plain; charset=utf-8");
            assert!(!bytes(rejected).await.is_empty());
            assert_eq!(read().await, before);
        }
        assert_eq!(json(write(json!({"LastPlayedDate":null,"Rating":null,"Played":null})).await).await, before);
        let cancelled = json!({"Played":true,"played":null,"PlayCount":6,"playCount":null,"Rating":11,"rating":null});
        assert_eq!(json(write(cancelled).await).await, before);
        assert_eq!(read().await, before);
        let zero = json(
            write(json!({"PlayCount":0,"PlaybackPositionTicks":0,"Rating":0,
            "LastPlayedDate":"2024-05-06T13:34:56.123456789+01:00"}))
            .await,
        )
        .await;
        assert_eq!(zero["PlayCount"], 0);
        assert_eq!(zero["PlaybackPositionTicks"], 0);
        assert_eq!(zero["Rating"], 0.0);
        assert_eq!(zero["LastPlayedDate"], "2024-05-06T12:34:56.1234567Z");
        assert_eq!(read().await, zero);
    }
}
