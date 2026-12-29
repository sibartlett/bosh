//! Moonfin Core 3.2.0's ten reads over the front router and a loopback
//! TMDB. The show fixture includes a missing episode and an upcoming one.
mod rows;

use super::*;
use crate::swiftfin::{self, Server, hiding, limit, work};

const NEXT: &str = "/Moonfin/Tmdb/NextEpisode?tmdbId=95396";
const RATING: &str = "/Moonfin/Tmdb/EpisodeRating?tmdbId=95396&season=1&episode=1";
const RATINGS: &str = "/Moonfin/Tmdb/SeasonRatings?tmdbId=95396&season=1";
const DETAILS: &str = "/Moonfin/Tmdb/Details?type=tv&tmdbId=95396";
const THUMB: &str = "/Moonfin/Tmdb/Thumb?type=tv&tmdbId=95396";
const PERSON: &str = "/Moonfin/Tmdb/PersonLinks?tmdbId=1001";
const REVIEWS: &str = "/Moonfin/Tmdb/Reviews?type=tv&tmdbId=95396&language=fr-CA";
const COMPANIES: &str = "/Moonfin/Tmdb/ProductionCompanies?type=tv&tmdbId=95396";
const LOGOS: &str = "/Moonfin/Tmdb/StudioLogos";
const IMAGE: &str = "/Moonfin/Tmdb/StudioImage/7";
const PING: &str = "/Moonfin/Ping";
const PATHS: [&str; 10] = [NEXT, RATING, RATINGS, DETAILS, THUMB, PERSON, REVIEWS, COMPANIES, LOGOS, IMAGE];

fn response(s: &Server, path: &str, body: Value) {
    s.tmdb.reply(path, None, 200, body.to_string().into_bytes());
}

fn fixtures(s: &Server) {
    response(
        s,
        "/3/tv/95396",
        json!({
            "id":95396, "overview":"Summary", "vote_count":200,"vote_average":8.5,
            "genres":[{"name":"Drama"}],"episode_run_time":[44],"backdrop_path":"/main.jpg",
            "images":{"backdrops":[{"file_path":"/wide.jpg","iso_639_1":"en"},{"file_path":"/plain.jpg"}],
                      "logos":[{"file_path":"/vector.svg"},{"file_path":"/logo.png","iso_639_1":"en"}]},
            "videos":{"results":[{"type":"Trailer","site":"YouTube","key":"x&v=badlink"},{"type":"Teaser","site":"YouTube","key":"aBc_123-XYZ"}]},
            "next_episode_to_air":{"episode_number":1,"season_number":2,"name":"New","air_date":"2027-01-17"},
            "production_companies":[{"id":7,"name":"Studio","logo_path":"/mark.png"},{"id":8,"name":"Name only","logo_path":"//private.example/logo.png"}],
            "ignored":"not returned"
        }),
    );
    response(
        s,
        "/3/person/1001",
        json!({"id":1001,"homepage":"https://person.example/",
        "external_ids":{"imdb_id":"nm001","twitter_id":"name","instagram_id":"../invalid","facebook_id":"a?b",
        "tiktok_id":"@safe","youtube_id":"channel"}}),
    );
    response(s, "/3/tv/95396/reviews", json!({"id":95396,"results":[]}));
    let reviews = json!({"id":95396,"results":[{"content":"   "},{"content":" Hello ","url":"https://www.themoviedb.org/review/abc",
        "created_at":"2026-11-18T00:00:00Z","author_details":{"name":"Author","rating":9,"avatar_path":"/pic.jpg"}},
        {"content":"![image](https://example.invalid) <script>","url":"javascript:bad","author_details":{"avatar_path":"/https://example.invalid"}}]});
    s.tmdb.reply("/3/tv/95396/reviews", Some("en-US"), 200, reviews.to_string().into_bytes());
    s.tmdb.reply("/t/p/w1280/wide.jpg", None, 200, swiftfin::jpeg(30, 20));
    s.tmdb.reply("/t/p/w300/mark.png", None, 200, swiftfin::logo_png(30, 20));
}

async fn status(s: &Server, token: &str, path: &str, expected: u16) {
    let r = s.send(Method::GET, path, None, Some(token)).await;
    assert_eq!(r.status(), expected, "{path}");
    assert!(bytes(r).await.is_empty());
}

async fn flags(s: &Server, token: &str, local: bool, outside: bool) {
    let ping = s.get(token, PING).await;
    for (k, v) in [
        ("tmdbAvailable", false),
        ("discoverChartsSupported", false),
        ("tmdbReviewsSupported", local),
        ("tmdbPersonLinksSupported", local),
        ("tmdbDetailsSupported", outside),
        ("tmdbThumbsSupported", outside),
    ] {
        assert_eq!(ping[k], v, "{k}");
    }
}

#[tokio::test]
async fn authenticated_reads_project_only_the_fields_core_uses() {
    let s = swiftfin::server().await;
    let (token, user) = s.sign_in().await;
    fixtures(&s);
    let before = s.tmdb.requests();
    for path in PATHS {
        assert_eq!(s.send(Method::GET, path, None, None).await.status(), 401);
        let join = if path.contains('?') { '&' } else { '?' };
        status(&s, &token, &format!("{path}{join}userId={}", Uuid::nil()), 404).await;
    }
    flags(&s, &token, true, false).await;
    status(&s, &token, IMAGE, 404).await;
    assert_eq!(s.tmdb.requests(), before);
    assert_eq!(
        s.get(&token, NEXT).await,
        json!({"success":true,"airDate":"2027-01-17","seasonNumber":2,"episodeNumber":1,"name":"New"})
    );
    assert_eq!(s.get(&token, RATING).await, json!({"success":true,"voteAverage":8.0}));
    let ratings = s.get(&token, RATINGS).await;
    assert_eq!(ratings["episodes"][0], json!({"episodeNumber":1,"voteAverage":8.0}));
    assert_eq!(ratings["episodes"].as_array().unwrap().len(), 5);
    let details = s.get(&token, DETAILS).await;
    assert_eq!(
        details,
        json!({"overview":"Summary","rating":8.5,"genres":["Drama"],"runTimeTicks":26_400_000_000u64,
        "backdropPath":"/plain.jpg","logoPath":"/logo.png","trailerUrl":"https://www.youtube.com/watch?v=aBc_123-XYZ"})
    );
    let companies = s.get(&token, COMPANIES).await;
    assert_eq!(companies["companies"][1]["hasLogo"], false);
    let logos = s.get(&token, LOGOS).await;
    assert_eq!(
        logos,
        json!({"success":true,"companies":[{"id":7,"name":"Studio","hasLogo":true,"logoUrl":"https://image.tmdb.org/t/p/w300/mark.png"}]})
    );
    assert_eq!(s.tmdb.requests(), before + 2);
    let adam = s.items(&token, "/Persons?searchTerm=adam").await;
    let person = s.get(&token, &format!("/Users/{user}/Items/{}", adam[0]["Id"].as_str().unwrap())).await;
    assert_eq!(person["ProviderIds"]["Tmdb"], "1001");
    let links = s.get(&token, PERSON).await;
    assert_eq!(
        links,
        json!({"success":true,"imdbId":"nm001","homepage":"https://person.example/","instagram":null,"twitter":"name","facebook":null,"tiktok":"@safe","youtube":"channel"})
    );
    let reviews = s.get(&token, REVIEWS).await;
    assert_eq!(
        reviews["reviews"][0],
        json!({"author":"Author","content":"Hello","rating":9.0,"createdAt":"2026-11-18T00:00:00Z","avatarUrl":"https://image.tmdb.org/t/p/w185/pic.jpg","url":"https://www.themoviedb.org/review/abc"})
    );
    let second = &reviews["reviews"][1];
    assert!(second["url"].is_null() && second["avatarUrl"].is_null());
    assert!(!second["content"].as_str().unwrap().contains("https://"));
    assert!(!second["content"].as_str().unwrap().contains(['[', '<']));
    assert_eq!(s.tmdb.queries("/3/tv/95396/reviews"), ["language=fr-CA", "language=en-US"]);
    for (path, join, mime, expected) in
        [(THUMB, '&', "image/jpeg", swiftfin::jpeg(30, 20)), (IMAGE, '?', "image/png", swiftfin::logo_png(30, 20))]
    {
        for _ in 0..2 {
            let r = s.send(Method::GET, &format!("{path}{join}api_key={token}"), None, None).await;
            assert_eq!(r.status(), 200);
            assert_eq!(r.headers()[header::CACHE_CONTROL], "private, no-store");
            assert_eq!(r.headers()[header::CONTENT_TYPE], mime);
            assert!(!r.headers().contains_key(header::LOCATION));
            assert_eq!(bytes(r).await, expected);
        }
    }
    assert_eq!(s.tmdb.requests(), before + 7);
    assert!(s.tmdb.queries("/3/tv/95396").iter().all(|q| !q.contains(&token)));
    s.clock.advance(Duration::from_secs(3601));
    status(&s, &token, IMAGE, 404).await;
    assert_eq!(s.get(&token, DETAILS).await, details);
    assert_eq!(s.tmdb.requests(), before + 8);
}

#[tokio::test]
async fn validation_and_hidden_identifiers_do_not_reach_the_provider() {
    let s = swiftfin::server().await;
    let (token, user) = s.sign_in().await;
    let before = s.tmdb.requests();
    for path in [
        "Details?type=movie&tmdbId=01",
        "Details?type=tv&tmdbId=95396&TMDBID=12",
        "Thumb?type=tv&imdbId=nm1",
        "Details?type=tv&tmdbId=0",
        "Details?type=tv&tmdbId=1234567890123",
        "Details?type=tv&imdbId=tt..%2F",
        "Details?type=tv&tmdbId=..%2F",
        "Reviews?type=tv&tmdbId=95396&language=en%26api_key=x",
        "Reviews?type=tv&tmdbId=95396&language=zz-9999x?",
        "PersonLinks?tmdbId=-1",
        "StudioImage/0",
        "EpisodeRating?tmdbId=95396&season=1&episode=0",
        "SeasonRatings?tmdbId=95396&season=10000",
        "ProductionCompanies?type=person&tmdbId=1",
        "NextEpisode",
    ] {
        status(&s, &token, &format!("/Moonfin/Tmdb/{path}"), 400).await;
    }
    for path in [
        "Details?type=movie&tmdbId=95396",
        "Details?type=tv&imdbId=tt1234",
        "PersonLinks?tmdbId=1",
        "EpisodeRating?tmdbId=95396&season=1&episode=999",
        "StudioImage/999",
    ] {
        status(&s, &token, &format!("/Moonfin/Tmdb/{path}"), 404).await;
    }
    limit(&s, &user, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await;
    flags(&s, &token, false, false).await;
    for path in PATHS {
        if path != LOGOS {
            status(&s, &token, path, 404).await;
        }
    }
    assert_eq!(s.tmdb.requests(), before);
}

#[tokio::test]
async fn cached_metadata_and_art_follow_current_access_and_episode_labels() {
    let s = swiftfin::server().await;
    let (token, user) = s.sign_in().await;
    fixtures(&s);
    for path in PATHS {
        assert_eq!(s.send(Method::GET, path, None, Some(&token)).await.status(), 200, "{path}")
    }
    let before = s.tmdb.requests();
    limit(&s, &user, hiding("private")).await;
    for name in ["Good News About Hell", "Hello, Ms. Cobel"] {
        let episode = work(&s.db, "episode", name).await;
        s.catalog.set_work_labels(episode, &["private".into()]).await.unwrap();
    }
    status(&s, &token, NEXT, 404).await;
    status(&s, &token, RATING, 404).await;
    let ratings = s.get(&token, RATINGS).await;
    assert_eq!(ratings["episodes"].as_array().unwrap().len(), 4);
    assert_eq!(ratings["episodes"][0]["episodeNumber"], 2);
    limit(&s, &user, limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..Default::default() }).await;
    for path in PATHS {
        if path != LOGOS {
            status(&s, &token, path, 404).await;
        }
    }
    assert_eq!(s.get(&token, LOGOS).await, json!({"success":true,"companies":[]}));
    assert_eq!(s.tmdb.requests(), before);
}

async fn enable_requests(s: &Server, library: Uuid, integration: &str) {
    let connection = Uuid::from_u128(if integration == "sonarr" { 999 } else { 998 });
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO connections (id,integration,name,roles,config,created,updated) VALUES (?1,?2,'Requests','[]','{}',0,0)")
        .bind(connection).bind(integration).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.catalog.set_import_target(library, Some(&catalog::ImportTarget { connection, root_folder: None })).await.unwrap();
}

#[tokio::test]
async fn outside_previews_require_unrestricted_discovery_for_that_kind_even_by_imdb() {
    let s = swiftfin::server().await;
    let (token, user) = s.sign_in().await;
    enable_requests(&s, s.library, "sonarr").await;
    flags(&s, &token, true, true).await;
    let outside = "/Moonfin/Tmdb/Details?type=tv&imdbId=tt1234567";
    response(&s, "/3/find/tt1234567", json!({"tv_results":[{"id":55}]}));
    response(&s, "/3/tv/55", json!({"id":55,"name":"Series","overview":"Preview","backdrop_path":"/outside.jpg"}));
    s.tmdb.reply("/t/p/w1280/outside.jpg", None, 200, swiftfin::jpeg(20, 10));
    assert_eq!(s.get(&token, outside).await["overview"], "Preview");
    let thumb = outside.replace("Details", "Thumb");
    assert_eq!(s.send(Method::GET, &thumb, None, Some(&token)).await.status(), 200);
    let before = s.tmdb.requests();
    status(&s, &token, "/Moonfin/Tmdb/Details?type=movie&tmdbId=55", 404).await;
    for limits in [
        limits::Limits::default(),
        hiding("secret"),
        limits::Limits {
            wanting: true,
            age: Some(limits::AgeLimit::Age { age: 17 }),
            unrated: true,
            ..Default::default()
        },
        limits::Limits { wanting: true, libraries: Some(vec![s.library]), ..Default::default() },
    ] {
        limit(&s, &user, limits).await;
        flags(&s, &token, true, false).await;
        status(&s, &token, outside, 404).await;
        status(&s, &token, &thumb, 404).await;
        status(&s, &token, "/Moonfin/Tmdb/Details?type=tv&tmdbId=55", 404).await;
    }
    assert_eq!(s.tmdb.requests(), before);
}

#[tokio::test]
async fn provider_errors_are_private_and_do_not_become_successful_cache_entries() {
    let s = swiftfin::server().await;
    let (token, _) = s.sign_in().await;
    for (code, expected) in [(404, 404), (500, 503), (0, 503), (302, 503), (429, 429)] {
        s.tmdb.reply("/3/tv/95396", None, code, b"private error".to_vec());
        status(&s, &token, DETAILS, expected).await;
        if expected == 503 {
            flags(&s, &token, false, false).await;
            s.clock.advance(Duration::from_secs(21));
            flags(&s, &token, true, false).await;
        }
    }
    let before = s.tmdb.requests();
    flags(&s, &token, false, false).await;
    status(&s, &token, PERSON, 429).await;
    assert_eq!(s.tmdb.requests(), before);
    s.clock.advance(Duration::from_secs(3600));
    response(&s, "/3/tv/95396", json!({"id":95396,"overview":"0123456789abcdef0123456789abcdef"}));
    status(&s, &token, DETAILS, 502).await;
    response(&s, "/3/tv/95396", json!({"id":1}));
    status(&s, &token, DETAILS, 502).await;
    fixtures(&s);
    assert_eq!(s.get(&token, DETAILS).await["overview"], "Summary");
    s.tmdb.reply("/3/person/1001", None, 401, b"key refused".to_vec());
    status(&s, &token, PERSON, 503).await;
    status(&s, &token, DETAILS, 503).await;
    flags(&s, &token, false, false).await;
}

#[tokio::test]
async fn closed_missing_and_refused_connections_advertise_nothing() {
    let s = swiftfin::server().await;
    let (token, _) = s.sign_in().await;
    let conn = &s.connections;
    let id = conn.store().first_id("tmdb").await.unwrap().unwrap();
    conn.close(id).await;
    status(&s, &token, DETAILS, 503).await;
    let provider = conn.registry().get("tmdb").unwrap();
    for key in [Value::Null, json!("refused")] {
        conn.store()
            .update(id, provider.as_ref(), "TMDB", &[integrations::Role::MetadataProvider], json!({"api_key":key}))
            .await
            .unwrap();
        assert!(conn.open(id).await.is_err());
        flags(&s, &token, false, false).await;
        status(&s, &token, DETAILS, 503).await;
    }
}

#[tokio::test]
async fn a_slow_reply_cannot_outlive_a_sign_in_or_a_library_grant() {
    for logout in [false, true] {
        let s = swiftfin::server().await;
        let (token, user) = s.sign_in().await;
        fixtures(&s);
        let mut held = s.tmdb.hold("tv/95396");
        let request = s.send(Method::GET, THUMB, None, Some(&token));
        let revoke = async {
            tokio::time::timeout(Duration::from_secs(5), held.asked()).await.unwrap();
            if logout {
                assert_eq!(s.send(Method::POST, "/Sessions/Logout", None, Some(&token)).await.status(), 204);
            } else {
                limit(&s, &user, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await;
            }
            held.go();
        };
        let (r, ()) = tokio::join!(request, revoke);
        assert_eq!(r.status(), if logout { 401 } else { 404 });
    }
}

#[tokio::test]
async fn movie_previews_prefer_tmdb_and_drop_unsafe_or_absent_fields() {
    let s = swiftfin::server().await;
    let (token, _) = s.sign_in().await;
    enable_requests(&s, movies(&s).await, "radarr").await;
    let before = s.tmdb.requests();
    let path = "/Moonfin/Tmdb/Details?type=movie&tmdbId=55&imdbId=tt123";
    response(
        &s,
        "/3/movie/55",
        json!({"id":55,"title":"Film","runtime":96,"vote_count":0,"vote_average":9,
        "backdrop_path":"/../escape.jpg","images":{"logos":[{"file_path":"//unsafe.example/logo.png"}]},
        "videos":{"results":[{"site":"YouTube","type":"Trailer","key":"a&b=1234567"}]}}),
    );
    assert_eq!(
        s.get(&token, path).await,
        json!({"overview":null,"genres":[],"rating":null,
        "runTimeTicks":57_600_000_000u64,"backdropPath":null,"logoPath":null,"trailerUrl":null})
    );
    status(&s, &token, &path.replace("Details", "Thumb"), 404).await;
    assert_eq!(s.tmdb.requests(), before + 1);
    response(&s, "/3/movie/56", json!({"id":56,"title":"Restricted","adult":true,"backdrop_path":"/main.jpg"}));
    status(&s, &token, "/Moonfin/Tmdb/Details?type=movie&tmdbId=56", 404).await;
    status(&s, &token, "/Moonfin/Tmdb/Thumb?type=movie&tmdbId=56", 404).await;
    response(&s, "/3/person/1001", json!({"id":1001,"homepage":"https://localhost./"}));
    assert!(s.get(&token, PERSON).await["homepage"].is_null());
    response(&s, "/3/tv/95396", json!({"id":95396}));
    status(&s, &token, NEXT, 404).await;
}

#[tokio::test]
async fn studio_queries_share_provider_facts_but_keep_each_profiles_lookups_private() {
    let s = swiftfin::server().await;
    let (token, _) = s.sign_in().await;
    fixtures(&s);
    let companies = s.get(&token, COMPANIES).await;
    let logos = s.get(&token, LOGOS).await;
    assert_eq!(logos["companies"][0]["id"], 7);
    assert_eq!(s.send(Method::GET, IMAGE, None, Some(&token)).await.status(), 200);
    let before = s.tmdb.requests();

    // The same app now uses another profile that sees the same show.
    switch_profile(&s).await;
    assert_eq!(s.get(&token, LOGOS).await, json!({"success":true,"companies":[]}));
    status(&s, &token, IMAGE, 404).await;
    assert_eq!(s.get(&token, COMPANIES).await, companies);
    assert_eq!(s.get(&token, LOGOS).await, logos);
    assert_eq!(s.send(Method::GET, IMAGE, None, Some(&token)).await.status(), 200);
    assert_eq!(s.tmdb.requests(), before);
}

async fn movies(s: &Server) -> Uuid {
    let local = sources_local::this_computer(&s.connections).await.unwrap();
    let movies = s
        .catalog
        .add_library(catalog::NewLibrary {
            name: "Films".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![catalog::NewLocation { connection: local, root: "/films".into() }],
        })
        .await
        .unwrap();
    movies.library.id
}

async fn switch_profile(s: &Server) -> Uuid {
    let guest = Uuid::from_u128(5);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO profiles (id, account_id, name, role, main, created)
                 SELECT ?1, account_id, 'Guest', 3, 0, 0 FROM jellyfin_tokens",
    )
    .bind(guest)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE jellyfin_tokens SET profile_id = ?1").bind(guest).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    guest
}
