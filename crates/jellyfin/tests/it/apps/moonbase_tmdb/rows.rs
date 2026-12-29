//! Moonfin 3.2.0's custom list editor, Home and media bar all send the
//! same requests. No provider or user keys outside the loopback fixture.
use super::*;

fn request(source: &str, name: &str, params: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("source", source)
        .append_pair("type", name)
        .append_pair("params", params)
        .finish();
    format!("/Moonfin/CustomRows/Items?{query}")
}

fn chart(name: &str) -> String {
    request("tmdb_chart", name, "{}")
}

async fn enabled() -> (Server, String, String) {
    let s = swiftfin::server().await;
    let (token, user) = s.sign_in().await;
    enable_requests(&s, s.library, "sonarr").await;
    let movies = movies(&s).await;
    enable_requests(&s, movies, "radarr").await;
    (s, token, user)
}

#[tokio::test]
async fn the_broad_flag_requires_both_kinds_and_discover_would_also_unlock_justwatch() {
    let s = swiftfin::server().await;
    let (token, _) = s.sign_in().await;
    let path = chart("movie/popular");
    let empty = json!({"success":true,"items":[]});
    // A local key can put this control on Home independently of Ping.
    assert_eq!(s.get(&token, &path).await, empty);
    enable_requests(&s, s.library, "sonarr").await;
    flags(&s, &token, true, true).await;
    let before = s.tmdb.requests();
    assert_eq!(s.get(&token, &path).await, empty);
    assert_eq!(s.tmdb.requests(), before);
    let mixed = chart("trending/all/day");
    response(
        &s,
        "/3/trending/all/day",
        json!({"results":[
            {"id":7,"media_type":"tv","name":"Show"},
            {"id":7,"media_type":"movie","title":"Movie"}
        ]}),
    );
    assert_eq!(s.get(&token, &mixed).await["items"].as_array().unwrap().len(), 1);
    enable_requests(&s, movies(&s).await, "radarr").await;
    let ping = s.get(&token, PING).await;
    assert_eq!(ping["tmdbAvailable"], true);
    assert_eq!(ping["tmdbThumbsSupported"], true);
    assert_eq!(ping["discoverChartsSupported"], false);
    assert_eq!(ping["mdblistAvailable"], false);
    assert_eq!(ping["recommendationsSupported"], true);
    assert_eq!(s.get(&token, &mixed).await["items"].as_array().unwrap().len(), 2);
    assert_eq!(s.tmdb.requests(), before + 1);
    let id = s.connections.store().first_id("tmdb").await.unwrap().unwrap();
    s.connections.close(id).await;
    flags(&s, &token, false, false).await;
    status(&s, &token, &mixed, 503).await;
}

#[tokio::test]
async fn all_home_chart_paths_use_fixed_destinations_and_project_typed_cards() {
    let (s, token, _) = enabled().await;
    let before = s.tmdb.requests();
    for name in [
        "movie/popular",
        "movie/top_rated",
        "movie/now_playing",
        "movie/upcoming",
        "tv/popular",
        "tv/top_rated",
        "tv/airing_today",
        "tv/on_the_air",
        "trending/movie/day",
        "trending/movie/week",
        "trending/tv/day",
        "trending/tv/week",
        "trending/all/day",
        "trending/all/week",
    ] {
        let provider = format!("/3/{name}");
        let tv = name.starts_with("tv/") || name.contains("/tv/");
        let mut card = if tv { json!({"id":17,"name":"Series"}) } else { json!({"id":17,"title":"Movie"}) };
        if name.contains("/all/") {
            card["media_type"] = json!("movie");
        }
        response(&s, &provider, json!({"results":[card]}));
        let path = format!("{}&language=fr-CA", chart(name));
        let result = s.get(&token, &path).await;
        assert_eq!(result["success"], true);
        let item = &result["items"][0];
        assert_eq!(item["type"], if tv { "Series" } else { "Movie" });
        assert_eq!(item["name"], item["type"]);
        assert_eq!(item["providerIds"], json!({"Tmdb":"17"}));
        assert!(item.get("id").is_none());
        assert_eq!(s.tmdb.queries(&provider), ["language=fr-CA"]);
    }
    assert_eq!(s.tmdb.requests(), before + 14);
}

#[tokio::test]
async fn named_discovery_presets_use_the_device_region_and_merge_popularity() {
    let (s, token, _) = enabled().await;
    response(&s, "/3/discover/movie", json!({"results":[{"id":5,"title":"Film","popularity":1}]}));
    response(&s, "/3/discover/tv", json!({"results":[{"id":5,"name":"Show","popularity":8}]}));
    for (name, kind, expected) in [
        ("korean_dramas", "tv", "with_original_language=ko&with_genres=18"),
        ("anime", "tv", "with_original_language=ja&with_genres=16"),
        (
            "hidden_gems",
            "movie",
            "vote_average.gte=7.5&vote_count.gte=300&vote_count.lte=2000&without_genres=99,10770&sort_by=vote_average.desc",
        ),
        (
            "new_digital_movies",
            "movie",
            "with_release_type=4&region=US&release_date.gte=2026-09-19&release_date.lte=2026-11-18",
        ),
    ] {
        let row = s.get(&token, &request("tmdb_discover", name, "{}")).await;
        assert_eq!(row["items"].as_array().unwrap().len(), 1);
        assert!(s.tmdb.queries(&format!("/3/discover/{kind}")).last().unwrap().contains(expected));
    }
    for (name, ids) in [
        ("netflix", "8"),
        ("prime_video", "9|119"),
        ("disney_plus", "337"),
        ("hbo_max", "1899|384"),
        ("apple_tv", "350"),
        ("paramount_plus", "531|2303"),
    ] {
        let path = request("tmdb_discover", &format!("provider_{name}"), r#"{"region":"ca"}"#);
        let row = s.get(&token, &path).await;
        assert_eq!(row["items"][0]["name"], "Show");
        assert_eq!(row["items"][1]["name"], "Film");
        for kind in ["movie", "tv"] {
            let query = format!(
                "with_watch_providers={ids}&watch_region=CA&with_watch_monetization_types=flatrate&sort_by=popularity.desc"
            );
            assert!(s.tmdb.queries(&format!("/3/discover/{kind}")).last().unwrap().contains(&query));
        }
    }
}

#[tokio::test]
async fn lists_and_collections_reject_wrong_identity_and_skip_invalid_entries() {
    let (s, token, _) = enabled().await;
    let list = request("tmdb", "user_list", r#"{"id":"19"}"#);
    let collection = request("tmdb", "movie_collection", r#"{"id":"19"}"#);
    response(&s, "/3/list/19", json!({"id":20,"items":[]}));
    status(&s, &token, &list, 502).await;
    response(
        &s,
        "/3/list/19",
        json!({"id":19,"total_pages":2,"items":[
            {"media_type":"person","name":"Person","id":3},
            {"media_type":"movie","title":"Adult","id":2,"adult":true},
            {"media_type":"tv","name":"Unknown","id":2,"adult":"false"},
            {"media_type":"tv","name":"Bad","id":0},
            {"media_type":"tv","name":"Bad","id":1000000000000_u64},
            {"id":2,"title":"Film","release_date":"2024-12-12","poster_path":"/poster.jpg",
            "backdrop_path":"https://example.invalid/private","overview":"Summary","vote_average":8.5,"popularity":22,"token":"private"},
            {"media_type":"tv","id":2,"name":"TV","first_air_date":"2025-01-09","backdrop_path":"/wide.jpg","poster_path":"//example.invalid/x.jpg"}
        ]}),
    );
    let r = s.send(Method::GET, &list, None, Some(&token)).await;
    assert_eq!(r.headers()[header::CACHE_CONTROL], "private, no-store");
    let data = swiftfin::json(r).await;
    assert_eq!(data["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        data["items"][0],
        json!({"providerIds":{"Tmdb":"2"},"name":"Film","type":"Movie","productionYear":2024,
        "posterUrl":"/poster.jpg","backdropUrl":null,"overview":"Summary","rating":8.5,"popularity":22.0})
    );
    assert_eq!(data["items"][1]["backdropUrl"], "/wide.jpg");
    assert!(data["items"][1]["posterUrl"].is_null());
    assert_eq!(s.tmdb.queries("/3/list/19"), ["language=en-US", "language=en-US", "language=en-US&page=2"]);
    response(
        &s,
        "/3/collection/19",
        json!({"id":19,"parts":[{"id":2,"title":"Another film"},{"id":2,"media_type":"tv","name":"Other"}]}),
    );
    let row = s.get(&token, &collection).await;
    assert_eq!(row["items"].as_array().unwrap().len(), 1);
    assert_eq!(row["items"][0]["name"], "Another film");
}

#[tokio::test]
async fn closed_sources_paths_and_parameters_cannot_select_an_outgoing_request() {
    let (s, token, _) = enabled().await;
    let path = chart("movie/popular");
    let before = s.tmdb.requests();
    assert_eq!(s.send(Method::GET, &path, None, None).await.status(), 401);
    status(&s, &token, &format!("{path}&userId={}", Uuid::nil()), 404).await;
    for (source, name, params) in [
        ("tmdb_chart", "movie/../account", "{}"),
        ("tmdb_chart", "movie/popular?api_key=x", "{}"),
        ("tmdb_chart", "https://example.invalid", "{}"),
        ("tmdb_chart", "movie/popular", "[]"),
        ("tmdb_chart", "movie/popular", r#"{"id":"123"}"#),
        ("tmdb_discover", "anime", r#"{"region":"US"}"#),
        ("tmdb_discover", "provider_other", "{}"),
        ("tmdb_discover", "provider_netflix", r#"{"region":"US&token=x"}"#),
        ("tmdb", "user_list", r#"{"id":"1","id":"2"}"#),
        ("tmdb", "user_list", r#"{"id":"1","key":"secret"}"#),
        ("tmdb", "movie_collection", r#"{"id":1}"#),
        ("tmdb", "user_list", r#"{"id":"01"}"#),
        ("tmdb", "user_list", r#"{"id":"../../1"}"#),
        ("tmdb", "user_list", r#"{"id":"1234567890123456789"}"#),
        ("tmdb", "user_list", r#"{"id":"0"}"#),
        ("tmdb", "user_list", r#"{"id":"https://example.invalid/1"}"#),
        ("mdblist", "list", "{}"),
        ("imdb", "imdb_top_250_movies", "{}"),
        ("letterboxd", "user_diary", "{}"),
        ("justwatch", "movie", "{}"),
    ] {
        status(&s, &token, &request(source, name, params), 400).await;
    }
    for extra in [
        "language=en%26key",
        "refresh=1",
        "userId=",
        "userId=|",
        "source=tmdb",
        "PARAMS=%7B%7D",
        "refresh=true&Refresh=false",
        "url=private",
        "tmdbApiKey=private",
    ] {
        status(&s, &token, &format!("{path}&{extra}"), 400).await;
    }
    assert_eq!(s.tmdb.requests(), before);
}

#[tokio::test]
async fn refresh_overwrites_only_this_profile_language_and_region_and_expires() {
    let (s, token, _) = enabled().await;
    let path = request("tmdb_discover", "new_digital_movies", r#"{"region":"CA"}"#);
    let changed = request("tmdb_discover", "new_digital_movies", r#"{"region":"US"}"#);
    let reply = |name| response(&s, "/3/discover/movie", json!({"results":[{"id":7,"title":name}]}));
    reply("First");
    let first = s.get(&token, &path).await;
    reply("New");
    assert_eq!(s.get(&token, &path).await, first);
    assert_eq!(s.get(&token, &changed).await["items"][0]["name"], "New");
    let french = format!("{path}&language=fr");
    assert_eq!(s.get(&token, &french).await["items"][0]["name"], "New");
    reply("Fresh");
    assert_eq!(s.get(&token, &format!("{path}&refresh=true")).await["items"][0]["name"], "Fresh");
    reply("Next");
    assert_eq!(s.get(&token, &path).await["items"][0]["name"], "Fresh");
    assert_eq!(s.get(&token, &french).await["items"][0]["name"], "New");
    s.clock.advance(Duration::from_secs(3601));
    assert_eq!(s.get(&token, &path).await["items"][0]["name"], "Next");
    let guest = switch_profile(&s).await;
    assert_eq!(s.get(&token, &path).await, json!({"success":true,"items":[]}));
    s.limits.set(guest, limits::Limits { wanting: true, ..Default::default() }).await.unwrap();
    reply("Guest");
    assert_eq!(s.get(&token, &path).await["items"][0]["name"], "Guest");
}

#[tokio::test]
async fn restricted_or_revoked_discovery_never_reads_or_refreshes_a_cached_list() {
    let (s, token, user) = enabled().await;
    let path = chart("tv/popular");
    response(&s, "/3/tv/popular", json!({"results":[{"id":95396,"name":"Local"},{"id":21,"name":"Outside"}]}));
    assert_eq!(s.get(&token, &path).await["items"].as_array().unwrap().len(), 2);
    let empty = json!({"success":true,"items":[]});
    let before = s.tmdb.requests();
    for restriction in [
        limits::Limits::default(),
        limits::Limits { wanting: true, ..hiding("private") },
        limits::Limits { wanting: true, libraries: Some(vec![s.library]), ..Default::default() },
        limits::Limits {
            wanting: true,
            age: Some(limits::AgeLimit::Age { age: 12 }),
            unrated: true,
            ..Default::default()
        },
    ] {
        limit(&s, &user, restriction).await;
        assert_eq!(s.get(&token, PING).await["tmdbAvailable"], false);
        assert_eq!(s.get(&token, &path).await, empty);
        assert_eq!(s.get(&token, &format!("{path}&refresh=true")).await, empty);
    }
    assert_eq!(s.tmdb.requests(), before);
    limit(&s, &user, limits::Limits { wanting: true, ..Default::default() }).await;
    let mut held = s.tmdb.hold("tv/popular");
    let refresh = format!("{path}&refresh=true");
    let fetch = s.send(Method::GET, &refresh, None, Some(&token));
    let revoke = async {
        tokio::time::timeout(Duration::from_secs(5), held.asked()).await.unwrap();
        limit(&s, &user, limits::Limits::default()).await;
        held.go();
    };
    let (result, ()) = tokio::join!(fetch, revoke);
    assert_eq!(swiftfin::json(result).await, empty);
}

#[tokio::test]
async fn provider_errors_do_not_echo_or_poison_rows_and_empty_results_replace_them() {
    let (s, token, _) = enabled().await;
    let path = chart("movie/popular");
    let provider = "/3/movie/popular";
    for (code, expected) in [(500, 503), (302, 503), (404, 404), (429, 429)] {
        s.tmdb.reply(provider, None, code, b"private".to_vec());
        status(&s, &token, &path, expected).await;
        if code != 404 {
            assert_eq!(s.get(&token, PING).await["tmdbAvailable"], false);
        }
        s.clock.advance(Duration::from_secs(3600));
    }
    response(&s, provider, json!({"results":[{"id":7,"title":"0123456789abcdef0123456789abcdef"}]}));
    status(&s, &token, &path, 502).await;
    response(&s, provider, json!({"results":[{"id":7,"title":"Film"}]}));
    assert_eq!(s.get(&token, &path).await["items"][0]["name"], "Film");
    let refresh = format!("{path}&refresh=true");
    response(&s, provider, json!({"results":[]}));
    let empty = json!({"success":true,"items":[]});
    assert_eq!(s.get(&token, &refresh).await, empty);
    assert_eq!(s.get(&token, &path).await, empty);
    s.tmdb.reply(provider, None, 401, b"private".to_vec());
    status(&s, &token, &refresh, 503).await;
    status(&s, &token, &path, 503).await;
    flags(&s, &token, false, false).await;
}

#[tokio::test]
async fn a_full_list_stops_paging_and_a_deleted_list_does_not_reappear_after_refresh() {
    let (s, token, _) = enabled().await;
    let path = request("tmdb", "user_list", r#"{"id":"11"}"#);
    let provider = "/3/list/11";
    let items: Vec<_> = (1..=501).map(|id| json!({"id":id,"title":"Film"})).collect();
    response(&s, provider, json!({"id":11,"items":items,"total_pages":42}));
    let result = s.get(&token, &path).await;
    assert_eq!(result["items"].as_array().unwrap().len(), 500);
    assert_eq!(s.tmdb.queries(provider), ["language=en-US"]);
    s.tmdb.reply(provider, None, 404, vec![]);
    status(&s, &token, &format!("{path}&refresh=true"), 404).await;
    status(&s, &token, &path, 404).await;
}

#[tokio::test]
async fn a_service_chart_only_asks_for_allowed_feeds_and_keeps_the_combined_cache_separate() {
    let s = swiftfin::server().await;
    let (token, _) = s.sign_in().await;
    enable_requests(&s, s.library, "sonarr").await;
    let path = request("tmdb_discover", "provider_netflix", "{}");
    response(&s, "/3/discover/tv", json!({"results":[{"id":3,"name":"Show"}]}));
    assert_eq!(s.get(&token, &path).await["items"][0]["type"], "Series");
    assert!(s.tmdb.queries("/3/discover/movie").is_empty());
    enable_requests(&s, movies(&s).await, "radarr").await;
    response(&s, "/3/discover/movie", json!({"results":[{"id":1,"title":"Movie"}]}));
    assert_eq!(s.get(&token, &path).await["items"].as_array().unwrap().len(), 2);
}
