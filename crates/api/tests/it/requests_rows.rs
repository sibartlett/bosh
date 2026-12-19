//! Requests' rows (catalog.md#requests-rows): TMDB's lists, fetched once a
//! day for the server by a job (run by hand here), of titles that aren't
//! here only, of the kinds a library takes requests for, and only for a
//! profile that may request them. TMDB is a local stand-in; the server is
//! the one titles that aren't here are tested on
//! ([`crate::not_here::server`]).

#![allow(clippy::unwrap_used)]

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::not_here::server;

/// Each row's kind and its titles' TMDB ids.
fn rows(page: &Value) -> Vec<(String, Vec<String>)> {
    page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let titles = row["titles"].as_array().unwrap().iter().map(|t| t["tmdb"].as_str().unwrap().to_owned());
            (row["kind"].as_str().unwrap().to_owned(), titles.collect())
        })
        .collect()
}

fn ids(ns: impl IntoIterator<Item = u32>) -> Vec<String> {
    ns.into_iter().map(|n| n.to_string()).collect()
}

#[tokio::test]
async fn requests_rows_hold_titles_that_arent_here_for_those_who_may_request() {
    let s = server().await;
    // Heat is here; the rest aren't. Shows are left out with only Radarr
    // to request through.
    let mut trending = vec![("movie", 949), ("tv", 601)];
    trending.extend((600..606).map(|n| ("movie", n)));
    s.fake.set_list("trending/all/week", &trending, None);
    // Popular leads with two of Trending's first line, which move back.
    let popular: Vec<(&str, u64)> = [600, 601, 610, 611, 612, 613].into_iter().map(|n| ("movie", n)).collect();
    s.fake.set_list("discover/movie", &popular, None);
    s.fake.set_list("discover/tv", &[("tv", 620), ("tv", 621), ("tv", 622)], None);
    let upcoming: Vec<(&str, u64)> = (630..636).map(|n| ("movie", n)).collect();
    s.fake.set_list("movie/upcoming", &upcoming, Some("2026-12-20"));

    let fetched = metadata::tmdb_lists::keep_when_due(&s.catalog, &s.connections).await.unwrap();
    assert!(matches!(fetched, Some(catalog::Fetched::Lists(_))), "a new server's lists are due");
    let again = metadata::tmdb_lists::keep_when_due(&s.catalog, &s.connections).await.unwrap();
    assert_eq!(again, None, "fetched for the day");

    // With nowhere to request, there are no rows.
    let page = s.ok("owner", Method::GET, "/api/v1/requests/rows", None).await;
    assert!(rows(&page).is_empty());
    let asked = s.fake.requests();

    s.add_radarr().await;
    let page = s.ok("owner", Method::GET, "/api/v1/requests/rows", None).await;
    let rows = rows(&page);
    let kinds: Vec<&str> = rows.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["trending", "popular", "cinemas"], "{rows:?}");
    assert_eq!(rows[0].1, ids(600..606), "no Heat, and no shows");
    assert_eq!(rows[1].1, ids([610, 611, 612, 613, 600, 601]), "Trending's first line moves back");
    assert_eq!(rows[2].1, ids(630..636));
    assert_eq!(page["rows"][0]["title"], "Trending this week");
    assert_eq!(page["rows"][2]["title"], "Coming to cinemas");
    let first = &page["rows"][0]["titles"][0];
    assert_eq!((&first["kind"], &first["title"]), (&serde_json::json!("movie"), &serde_json::json!("Title 600")));
    assert!(first.get("out").is_none(), "only Coming to cinemas says when");
    assert_eq!(page["rows"][2]["titles"][0]["out"], "2026-12-20");
    let more: Vec<&Value> = page["rows"].as_array().unwrap().iter().map(|r| &r["more"]).collect();
    assert_eq!(more, [&json!(false); 3], "no list holds more than its row");
    assert_eq!(s.fake.requests(), asked, "visits don't ask TMDB");
    let options = s.ok("owner", Method::GET, "/api/v1/requests/options", None).await;
    assert_eq!(options["not_here"], "on");

    for who in ["guest", "sam"] {
        let page = s.ok(who, Method::GET, "/api/v1/requests/rows", None).await;
        assert!(page["rows"].as_array().unwrap().is_empty(), "{who} may not request titles that aren't here");
    }
    let paths = s.fake.paths();
    for path in ["/3/trending/all/week", "/3/discover/movie", "/3/discover/tv", "/3/movie/upcoming"] {
        assert_eq!(paths.iter().filter(|p| *p == path).count(), 1, "{path} asked once");
    }
    // With TMDB gone its lists go too, and the options say why, rather
    // than that the lists are to come.
    for info in s.connections.store().list().await.unwrap() {
        if info.integration == "tmdb" {
            s.connections.close(info.id).await;
            s.connections.store().delete(info.id).await.unwrap();
        }
    }
    let page = s.ok("owner", Method::GET, "/api/v1/requests/rows", None).await;
    assert!(page["rows"].as_array().unwrap().is_empty(), "{page}");
    let list = s.ok("owner", Method::GET, "/api/v1/requests/rows/trending", None).await;
    assert!(list["titles"].as_array().unwrap().is_empty(), "{list}");
    let options = s.ok("owner", Method::GET, "/api/v1/requests/options", None).await;
    assert_eq!(options["not_here"], "no_tmdb");
    let options = s.ok("sam", Method::GET, "/api/v1/requests/options", None).await;
    assert_eq!(options["not_here"], "off", "not shown them anyway");
    for gone in ["/api/v1/discover", "/api/v1/discover/shown"] {
        assert_eq!(s.send("owner", Method::GET, gone, None).await.status(), axum::http::StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn a_rows_see_all_is_its_whole_list_for_those_who_may_request() {
    let s = server().await;
    // Forty-five trending films, Heat among them: three of TMDB's pages.
    let mut trending: Vec<(&str, u64)> = (700..744).map(|n| ("movie", n)).collect();
    trending.insert(3, ("movie", 949));
    s.fake.set_list("trending/all/week", &trending, None);
    let upcoming: Vec<(&str, u64)> = (630..634).map(|n| ("movie", n)).collect();
    s.fake.set_list("movie/upcoming", &upcoming, Some("2026-12-20"));
    metadata::tmdb_lists::keep_when_due(&s.catalog, &s.connections).await.unwrap();
    let pages = s.fake.paths().iter().filter(|p| *p == "/3/trending/all/week").count();
    assert_eq!(pages, 3, "a page at a time, until the list ends");

    // With nowhere to request, there's no list.
    let none = s.send("owner", Method::GET, "/api/v1/requests/rows/trending", None).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
    s.add_radarr().await;
    let asked = s.fake.requests();
    let list = s.ok("owner", Method::GET, "/api/v1/requests/rows/trending", None).await;
    assert_eq!((&list["kind"], &list["title"]), (&json!("trending"), &json!("Trending this week")));
    let titles = |list: &Value| -> Vec<String> {
        list["titles"].as_array().unwrap().iter().map(|t| t["tmdb"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(titles(&list), ids(700..744), "every one that isn't here, in TMDB's order");
    let page = s.ok("owner", Method::GET, "/api/v1/requests/rows", None).await;
    assert_eq!(rows(&page)[0].1, ids(700..720), "the row holds twenty");
    assert_eq!(page["rows"][0]["more"], true, "and its list more");
    assert_eq!(s.fake.requests(), asked, "visits don't ask TMDB");

    // Too few for a row, Coming to cinemas still lists them, with their dates.
    assert!(rows(&page).iter().all(|(kind, _)| kind != "cinemas"));
    let cinemas = s.ok("owner", Method::GET, "/api/v1/requests/rows/cinemas", None).await;
    assert_eq!(titles(&cinemas), ids(630..634));
    assert_eq!(cinemas["titles"][0]["out"], "2026-12-20");
    // Nothing to list is an empty list, not a missing one.
    let like = s.ok("owner", Method::GET, "/api/v1/requests/rows/like_requested", None).await;
    assert_eq!(like["titles"], json!([]));

    for who in ["guest", "sam"] {
        let response = s.send(who, Method::GET, "/api/v1/requests/rows/trending", None).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{who} may not request titles that aren't here");
    }
    let unknown = s.send("owner", Method::GET, "/api/v1/requests/rows/genres", None).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}
