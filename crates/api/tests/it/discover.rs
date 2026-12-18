//! Discover (catalog.md#discover): the server's rows, TMDB's lists fetched
//! once a day for the server by a job (run by hand here), titles that aren't here only for a profile
//! shown them, and Discover in the navigation only with enough to show.
//! TMDB is a local stand-in; the server is the one titles that aren't here
//! are tested on ([`crate::not_here::server`]).

#![allow(clippy::unwrap_used)]

use axum::http::Method;
use serde_json::Value;

use crate::not_here::server;

/// Each row's kind and its titles: a work's title, or a title that isn't
/// here's TMDB id.
fn rows(page: &Value) -> Vec<(String, Vec<String>)> {
    page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let items =
                row["items"].as_array().unwrap().iter().map(|item| match (item.get("work"), item.get("not_here")) {
                    (Some(work), None) => work["title"].as_str().unwrap().to_owned(),
                    (None, Some(title)) => format!("tmdb:{}", title["tmdb"].as_str().unwrap()),
                    _ => panic!("a card is a work or a title that isn't here: {item}"),
                });
            (row["kind"].as_str().unwrap().to_owned(), items.collect())
        })
        .collect()
}

#[tokio::test]
async fn discover_mixes_tmdbs_lists_with_whats_here_for_those_who_may_request() {
    let s = server().await;
    // Heat is here; the rest aren't.
    let trending = [("movie", 600), ("movie", 949), ("tv", 601), ("movie", 602), ("movie", 603), ("tv", 604)];
    s.fake.set_list("trending/all/week", &trending, None);
    s.fake.set_list("discover/movie", &[("movie", 610), ("movie", 611), ("movie", 612)], None);
    s.fake.set_list("discover/tv", &[("tv", 620), ("tv", 621), ("tv", 622)], None);
    // Out next month, and one out already.
    let upcoming = [("movie", 630), ("movie", 631), ("movie", 632), ("movie", 633), ("movie", 634), ("movie", 635)];
    s.fake.set_list("movie/upcoming", &upcoming, Some("2026-12-20"));

    let work_out = || metadata::discover::work_out(&s.catalog, &s.connections);
    let worked = work_out().await.unwrap();
    assert!(matches!(worked.fetched, catalog::Fetched::Lists(_)) && worked.libraries, "a new server's lists are due");
    let worked = work_out().await.unwrap();
    assert_eq!(worked.fetched, catalog::Fetched::NotAsked, "TMDB's are fetched for the day");
    assert!(!worked.libraries, "and the libraries' are worked out for the hour");

    // With nowhere to request, only Heat shows: too little to discover.
    let page = s.ok("owner", Method::GET, "/api/v1/discover", None).await;
    assert!(rows(&page).is_empty());
    let shown = s.ok("owner", Method::GET, "/api/v1/discover/shown", None).await;
    assert_eq!(shown["shown"], false);
    let asked = s.fake.requests();

    s.add_radarr().await;
    let page = s.ok("owner", Method::GET, "/api/v1/discover", None).await;
    let rows = rows(&page);
    let kinds: Vec<&str> = rows.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["trending", "coming_soon", "popular"], "{rows:?}");
    assert_eq!(rows[0].1, ["tmdb:600", "Heat", "tmdb:601", "tmdb:602", "tmdb:603", "tmdb:604"]);
    assert_eq!(rows[2].1, ["tmdb:610", "tmdb:620", "tmdb:611", "tmdb:621", "tmdb:612", "tmdb:622"]);
    assert_eq!(page["rows"][0]["title"], "Trending this week");
    let heat = &page["rows"][0]["items"][1]["work"];
    assert_eq!(heat["kind"], "movie");
    let title = &page["rows"][0]["items"][0]["not_here"];
    assert_eq!((&title["kind"], &title["title"]), (&serde_json::json!("movie"), &serde_json::json!("Title 600")));
    assert_eq!(s.fake.requests(), asked, "visits don't ask TMDB");
    let shown = s.ok("owner", Method::GET, "/api/v1/discover/shown", None).await;
    assert_eq!(shown["shown"], true);

    for who in ["guest", "sam"] {
        let page = s.ok(who, Method::GET, "/api/v1/discover", None).await;
        assert!(page["rows"].as_array().unwrap().is_empty(), "{who} isn't shown titles that aren't here");
    }
    let paths = s.fake.paths();
    for path in ["/3/trending/all/week", "/3/discover/movie", "/3/discover/tv", "/3/movie/upcoming"] {
        assert_eq!(paths.iter().filter(|p| *p == path).count(), 1, "{path} asked once");
    }
}
