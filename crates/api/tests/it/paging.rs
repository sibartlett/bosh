//! Lists paged by keyset through the API (api.md#listings): collections'
//! works in each order, a library's collections, its box sets and works, and
//! playlists' entries, paged as things come, go and move between pages;
//! `limit`'s bounds and places that can't be read; and that a place never
//! shows a profile what it may not see.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{BoxSetInfo, BoxSetPartInfo, Catalog};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

/// The owner, an administrator.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// A member's main profile, with no limits.
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// Another profile of Sam's account: the one limited.
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };

const MOVIES: Uuid = Uuid::from_u128(1000);
const KIDS: Uuid = Uuid::from_u128(1001);
/// 2026-11-18, in ms.
const NOW: i64 = 1_795_000_000_000;
const DAY: i64 = 86_400_000;

const BAD_LIMIT: &str = "`limit` must be a number from 1 to 200.";
const BAD_AFTER: &str = "That page's place can't be read: start from the first page.";

/// A film: its id's number, title, year, audience rating and days since it
/// was added.
type Film = (u128, &'static str, Option<i64>, Option<f64>, i64);

/// Movies' films: years and ratings missing on some, and ties on each.
const FILMS: [Film; 14] = [
    (1, "Alien", Some(1979), Some(8.5), 10),
    (2, "Arrival", Some(2016), Some(7.9), 9),
    (3, "Brazil", None, Some(7.9), 9),
    (4, "Casablanca", Some(1942), Some(8.5), 8),
    (5, "Dune", Some(2021), None, 7),
    (6, "Heat", Some(1995), Some(8.3), 7),
    (7, "Inception", Some(2010), Some(8.8), 6),
    (8, "Jaws", Some(1975), None, 5),
    (9, "Memento", None, Some(8.4), 5),
    (10, "Nope", Some(2022), Some(6.8), 4),
    (11, "Psycho", Some(1960), Some(8.5), 3),
    (12, "Ronin", Some(1995), Some(7.9), 3),
    (13, "Se7en", Some(1995), None, 2),
    (14, "Zodiac", None, None, 1),
];
/// Kids Movies' films.
const KIDS_FILMS: [Film; 2] = [(21, "Cars", Some(2006), Some(7.2), 2), (22, "Up", Some(2009), Some(8.3), 1)];
/// Labelled Scary, which the kid's profile doesn't see.
const SCARY: [&str; 3] = ["Alien", "Jaws", "Psycho"];

/// Signed in as the profile the request's `x-as` header names.
struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("sam") => Some(SAM),
            Some("kid") => Some(KID),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    clock: Arc<ManualClock>,
    api: Served,
}

/// Movies with [`FILMS`], Kids Movies with [`KIDS_FILMS`], and Sam's
/// household.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let catalog = Catalog::new(context.clone(), db.clone());
    let mut tx = db.write().await.unwrap();
    for (id, name, position) in [(MOVIES, "Movies", 1), (KIDS, "Kids Movies", 2)] {
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, ?2, 'movies', ?3, 'en', 'US', 0, 0)",
        )
        .bind(id)
        .bind(name)
        .bind(position)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    for (account, name) in [(OWNER.account, "owner"), (SAM.account, "sam")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in [(OWNER, "Owner", 1, 1), (SAM, "Sam", 3, 1), (KID, "Kid", 3, 0)] {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, ?5, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
            .bind(role)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts::Accounts::new(context.clone(), db.clone()),
        catalog.clone(),
        connections,
        jobs,
        Arc::new(As),
    );
    let s = Server { _dir: dir, db, catalog, clock, api: api.into() };
    for film in FILMS {
        s.film(film, MOVIES).await;
    }
    for film in KIDS_FILMS {
        s.film(film, KIDS).await;
    }
    for title in SCARY {
        let uri = format!("/api/v1/works/{}/labels", id(title));
        s.ok("owner", Method::PUT, &uri, Some(json!({ "labels": ["Scary"] }))).await;
    }
    s
}

/// A film's id, by its title.
fn id(title: &str) -> Uuid {
    let (n, ..) = FILMS.iter().chain(&KIDS_FILMS).find(|f| f.1 == title).unwrap();
    Uuid::from_u128(*n)
}

/// `uri` with `query` added.
fn with(uri: &str, query: &str) -> String {
    format!("{uri}{}{query}", if uri.contains('?') { '&' } else { '?' })
}

/// A page's works' (or collections') titles.
fn titles(page: &Value) -> Vec<String> {
    page["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
}

/// A page of a playlist's entries: its works' titles.
fn entry_titles(page: &Value) -> Vec<String> {
    page["items"].as_array().unwrap().iter().map(|e| e["work"]["title"].as_str().unwrap().to_owned()).collect()
}

/// A page of box sets: their names.
fn names(page: &Value) -> Vec<String> {
    page["items"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_owned()).collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

/// Each once, none twice.
fn once(seen: &[String]) {
    let unique: HashSet<&String> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len(), "doubled: {seen:?}");
}

/// The films of Movies by `key` (none first ascending, last descending),
/// then by sort title and id, as a rule sorts them.
fn by(key: fn(&Film) -> Option<f64>, descending: bool) -> Vec<String> {
    by_in(&FILMS, key, descending)
}

/// [`by`], of `films`.
fn by_in(films: &[Film], key: fn(&Film) -> Option<f64>, descending: bool) -> Vec<String> {
    let mut films: Vec<&Film> = films.iter().collect();
    films.sort_by(|a, b| {
        let order = match (key(a), key(b)) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Less,
            (Some(_), None) => std::cmp::Ordering::Greater,
            (Some(x), Some(y)) => x.total_cmp(&y),
        };
        let order = if descending { order.reverse() } else { order };
        order.then_with(|| catalog::sort_title(a.1).cmp(&catalog::sort_title(b.1))).then(a.0.cmp(&b.0))
    });
    films.iter().map(|f| f.1.to_owned()).collect()
}

#[allow(clippy::cast_precision_loss, reason = "years")]
fn year(film: &Film) -> Option<f64> {
    film.2.map(|y| y as f64)
}

fn rating(film: &Film) -> Option<f64> {
    film.3
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

impl Server {
    async fn film(&self, (n, title, year, rating, days_ago): Film, library: Uuid) {
        let id = Uuid::from_u128(n);
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, date, audience_rating,
                                audience_votes, min_age, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?3, ?4, ?4 || '-06-01', ?5, 500, 0, 'provider', 0)",
        )
        .bind(id)
        .bind(title)
        .bind(catalog::sort_title(title))
        .bind(year)
        .bind(rating)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?2, ?2, 'movie', 1, 1, ?3)",
        )
        .bind(library)
        .bind(id)
        .bind(NOW - days_ago * DAY)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO work_ids (work_id, kind, provider, value) VALUES (?1, 'movie', 'tmdb', ?2)")
            .bind(id)
            .bind(n.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    /// Takes a film out of its library, as if its files went.
    async fn gone(&self, title: &str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("DELETE FROM library_works WHERE work_id = ?1").bind(id(title)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn send(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-as", who);
        let (request, body) = match body {
            Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
            None => (request, Body::empty()),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn ok(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> Value {
        let response = self.send(who, method, uri, body).await;
        let status = response.status();
        let answer = json(response).await;
        assert!(status.is_success(), "{uri}: {status} {answer}");
        answer
    }

    async fn status(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> StatusCode {
        self.send(who, method, uri, body).await.status()
    }

    /// The message `uri` is refused with, as a bad request.
    async fn refused(&self, who: &str, uri: &str) -> String {
        let response = self.send(who, Method::GET, uri, None).await;
        let status = response.status();
        let answer = json(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {answer}");
        answer["message"].as_str().unwrap().to_owned()
    }

    /// A page of `uri`, `limit` long, after `after`.
    async fn page(&self, who: &str, uri: &str, limit: u32, after: Option<&str>) -> Value {
        let uri = with(uri, &format!("limit={limit}"));
        let uri = match after {
            Some(after) => with(&uri, &format!("after={after}")),
            None => uri,
        };
        self.ok(who, Method::GET, &uri, None).await
    }

    /// Every page of `uri`, `limit` long, from `after`: what `read` reads of
    /// each, in turn. Each page but the last is full, and the last has no
    /// `next`.
    async fn rest(
        &self,
        who: &str,
        uri: &str,
        limit: u32,
        mut after: Option<String>,
        read: fn(&Value) -> Vec<String>,
    ) -> Vec<String> {
        let mut seen = Vec::new();
        for _ in 0..100 {
            let page = self.page(who, uri, limit, after.as_deref()).await;
            let items = read(&page);
            assert!(items.len() <= limit as usize, "{page}");
            seen.extend(items.iter().cloned());
            match page.get("next").and_then(Value::as_str) {
                Some(next) => {
                    assert_eq!(items.len(), limit as usize, "a page short before the end: {page}");
                    after = Some(next.to_owned());
                }
                None => return seen,
            }
        }
        panic!("no end to {uri}");
    }

    async fn all(&self, who: &str, uri: &str, limit: u32, read: fn(&Value) -> Vec<String>) -> Vec<String> {
        self.rest(who, uri, limit, None, read).await
    }

    /// A collection made in `library` by the owner: its works' uri.
    async fn collection(&self, library: Uuid, body: Value) -> String {
        let made =
            self.ok("owner", Method::POST, &format!("/api/v1/libraries/{library}/collections"), Some(body)).await;
        format!("/api/v1/collections/{}/works", made["id"].as_str().unwrap())
    }

    /// A smart collection of every film in Movies, by `sort`, with a
    /// `limit` if given: its works' uri.
    async fn smart(&self, title: &str, sort: Value, limit: Option<u32>) -> String {
        let mut rule = json!({ "version": 1, "kind": "movie", "match": { "all": [] }, "sort": sort });
        if let Some(limit) = limit {
            rule["limit"] = json!(limit);
        }
        self.collection(MOVIES, json!({ "title": title, "rule": rule })).await
    }

    /// The kid's profile limited to Movies, without what's Scary.
    async fn limit_the_kid(&self) {
        let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
        self.ok("sam", Method::PUT, &limits, Some(json!({ "hidden": ["scary"], "libraries": [MOVIES] }))).await;
    }

    /// A box set of `films`, named `name`.
    async fn box_set(&self, n: u128, name: &str, films: &[&str]) -> Uuid {
        let set = Uuid::from_u128(5000 + n);
        let provider_id = (5000 + n).to_string();
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
             VALUES (?1, 'tmdb', ?2, ?3, lower(?3), 0, 0)",
        )
        .bind(set)
        .bind(&provider_id)
        .bind(name)
        .execute(&mut *tx)
        .await
        .unwrap();
        for film in films {
            sqlx::query("INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, 'tmdb', ?2, ?3)")
                .bind(id(film))
                .bind(&provider_id)
                .bind(name)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        let parts = films
            .iter()
            .map(|film| {
                let (n, title, year, ..) = FILMS.iter().chain(&KIDS_FILMS).find(|f| f.1 == *film).unwrap();
                BoxSetPartInfo { id: n.to_string(), title: (*title).into(), date: year.map(|y| format!("{y}-06-01")) }
            })
            .collect();
        let info = BoxSetInfo { name: name.into(), summary: None, posters: vec![], backdrops: vec![], parts };
        assert!(self.catalog.write_box_set_info(set, 1, &info).await.unwrap());
        set
    }

    /// A playlist of Sam's or the kid's, of `films`: its id and its entries'
    /// ids, in order.
    async fn playlist(&self, who: &str, title: &str, films: &[&str]) -> (String, Vec<String>) {
        let works: Vec<Uuid> = films.iter().map(|f| id(f)).collect();
        let made =
            self.ok(who, Method::POST, "/api/v1/playlists", Some(json!({ "title": title, "works": works }))).await;
        let id = made["id"].as_str().unwrap().to_owned();
        let all = self.page(who, &format!("/api/v1/playlists/{id}/entries"), 200, None).await;
        let entries = all["items"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().to_owned()).collect();
        (id, entries)
    }
}

#[tokio::test]
async fn a_page_checks_visibility_before_reporting_another_orders_cursor() {
    let s = server().await;
    let chosen = [id("Alien"), id("Jaws"), id("Psycho")];
    let uri = s.collection(MOVIES, json!({ "title": "Horror", "works": chosen })).await;
    let detail = uri.trim_end_matches("/works");
    assert_eq!(s.ok("kid", Method::GET, detail, None).await["count"], 3);
    let first = s.page("kid", &uri, 1, None).await;
    let after = first["next"].as_str().unwrap();
    let wrong = with(&uri, &format!("sort=title&after={after}"));
    assert_eq!(s.refused("kid", &wrong).await, BAD_AFTER);
    s.limit_the_kid().await;
    for path in [detail.to_owned(), uri.clone(), with(&uri, &format!("after={after}")), wrong] {
        assert_eq!(s.status("kid", Method::GET, &path, None).await, StatusCode::NOT_FOUND, "{path}");
    }
    // Malformed places are still rejected before the lookup.
    assert_eq!(s.refused("kid", &with(&uri, "after=bad")).await, BAD_AFTER);
    assert_eq!(titles(&s.page("sam", &uri, 1, Some(after)).await), ["Jaws"]);

    // Follow the work at its new position even if the page now starts past the end.
    let moved = format!("{uri}/{}/position", id("Alien"));
    assert_eq!(s.status("owner", Method::PUT, &moved, Some(json!({"index":2}))).await, StatusCode::NO_CONTENT);
    assert_eq!(s.status("kid", Method::GET, &uri, None).await, StatusCode::NOT_FOUND);
    let end = s.page("sam", &uri, 1, Some(after)).await;
    assert!(titles(&end).is_empty());
    assert_eq!(end["total"], 3);
    assert!(end.get("next").is_none());
}

#[tokio::test]
async fn a_smart_page_follows_the_viewer_and_the_day_after_opening() {
    let s = server().await;
    let rule = json!({"version":1,"kind":"movie","match":{"all":[
        {"field":"added","op":"in_last","values":[2],"unit":"days"},
        {"field":"watch_state","op":"is","values":["unwatched"]}
    ]}});
    let uri = s.collection(MOVIES, json!({"title":"New","rule":rule})).await;
    let detail = uri.trim_end_matches("/works");
    assert_eq!(s.ok("sam", Method::GET, detail, None).await["count"], 2);
    let first = s.page("sam", &uri, 1, None).await;
    assert_eq!(titles(&first), ["Se7en"]);
    s.catalog.mark_watched(SAM.profile, id("Zodiac"), catalog::Mark::Watched).await.unwrap();
    let end = s.page("sam", &uri, 1, first["next"].as_str()).await;
    assert_eq!(end["total"], 1);
    assert!(titles(&end).is_empty());
    assert_eq!(s.ok("sam", Method::GET, detail, None).await["count"], 1);
    assert_eq!(titles(&s.page("kid", &uri, 10, None).await), ["Se7en", "Zodiac"]);

    // Nothing changed on disk. Only Zodiac still qualifies, and Sam watched it.
    s.clock.advance(Duration::from_secs(86400));
    let empty = s.page("sam", &uri, 1, None).await;
    assert_eq!(empty["total"], 0);
    assert!(titles(&empty).is_empty());
    assert_eq!(titles(&s.page("kid", &uri, 10, None).await), ["Zodiac"]);
    s.clock.advance(Duration::from_secs(86400));
    assert_eq!(s.status("sam", Method::GET, &uri, None).await, StatusCode::NOT_FOUND);
    assert_eq!(s.page("owner", &uri, 10, None).await["total"], 0);
}

#[tokio::test]
async fn a_manual_collection_pages_in_each_of_its_orders() {
    let s = server().await;
    // Chosen in an order of their own: the films backwards.
    let chosen: Vec<Uuid> = FILMS.iter().rev().map(|f| Uuid::from_u128(f.0)).collect();
    let uri = s.collection(MOVIES, json!({ "title": "Mine", "works": chosen })).await;
    for sort in ["custom", "release", "title", "added"] {
        let sorted = with(&uri, &format!("sort={sort}"));
        let whole = s.page("owner", &sorted, 200, None).await;
        assert_eq!(whole["total"], 14);
        assert!(whole.get("next").is_none(), "{whole}");
        let whole = titles(&whole);
        for limit in [1, 3, 5] {
            assert_eq!(s.all("owner", &sorted, limit, titles).await, whole, "{sort} by {limit}");
        }
        let expected: Vec<String> = match sort {
            "custom" => FILMS.iter().rev().map(|f| f.1.to_owned()).collect(),
            // By date, those without last; ties in its own order.
            "release" => {
                let mut films: Vec<&Film> = FILMS.iter().rev().collect();
                films.sort_by_key(|f| (f.2.is_none(), f.2));
                films.iter().map(|f| f.1.to_owned()).collect()
            }
            "title" => by(|_| None, false),
            // The latest first; ties in its own order.
            _ => {
                let mut films: Vec<&Film> = FILMS.iter().rev().collect();
                films.sort_by_key(|f| f.4);
                films.iter().map(|f| f.1.to_owned()).collect()
            }
        };
        assert_eq!(whole, expected, "{sort}");
        // Each page counts them all.
        let first = s.page("owner", &sorted, 2, None).await;
        assert_eq!(first["total"], 14);
    }
}

#[tokio::test]
async fn a_manual_collections_pages_hold_as_works_come_and_go() {
    let s = server().await;
    let some: Vec<Uuid> = FILMS.iter().filter(|f| f.1 != "Zodiac").map(|f| Uuid::from_u128(f.0)).collect();
    for (n, sort) in ["custom", "release", "title", "added"].into_iter().enumerate() {
        let uri = s.collection(MOVIES, json!({ "title": format!("Mine {n}"), "works": some })).await;
        let collection = uri.trim_end_matches("/works").to_owned();
        let sorted = with(&uri, &format!("sort={sort}"));
        let before = s.all("owner", &sorted, 200, titles).await;
        let first = s.page("owner", &sorted, 4, None).await;
        let seen = titles(&first);
        assert_eq!(seen, before[..4]);
        // The work it ends on is taken out, as is one not yet seen, and one
        // comes in.
        let (anchor, unseen) = (seen[3].clone(), before[8].clone());
        for title in [&anchor, &unseen] {
            let uri = format!("{collection}/works/{}", id(title));
            assert_eq!(s.status("owner", Method::DELETE, &uri, None).await, StatusCode::NO_CONTENT, "{sort}");
        }
        let added = json!({ "works": [id("Zodiac")] });
        s.ok("owner", Method::POST, &uri, Some(added)).await;
        let next = first["next"].as_str().unwrap().to_owned();
        let rest = s.rest("owner", &sorted, 4, Some(next), titles).await;
        let mut all = seen.clone();
        all.extend(rest.iter().cloned());
        once(&all);
        // Each there throughout is seen once, in order.
        let kept: Vec<String> = before.iter().filter(|t| **t != unseen).cloned().collect();
        let in_order: Vec<String> = all.iter().filter(|t| kept.contains(t)).cloned().collect();
        assert_eq!(in_order, kept, "{sort}");
        assert!(!all.contains(&unseen), "{sort}");
        // The one come in is there when it's after the page's end: the
        // latest added is first.
        assert_eq!(rest.contains(&"Zodiac".to_owned()), sort != "added", "{sort}: {rest:?}");
    }
}

#[tokio::test]
async fn a_smart_collection_pages_by_its_rule_with_missing_keys_and_ties() {
    let s = server().await;
    let orders: [(&str, Value, Vec<String>); 4] = [
        ("Old First", json!({ "by": "year" }), by(year, false)),
        ("New First", json!({ "by": "year", "descending": true }), by(year, true)),
        ("Best First", json!({ "by": "audience_rating", "descending": true }), by(rating, true)),
        ("Worst First", json!({ "by": "audience_rating" }), by(rating, false)),
    ];
    for (title, sort, expected) in orders {
        let uri = s.smart(title, sort, None).await;
        let whole = s.page("owner", &uri, 200, None).await;
        assert_eq!(whole["total"], 14);
        assert_eq!(titles(&whole), expected, "{title}");
        for limit in [1, 2, 3, 4] {
            assert_eq!(s.all("owner", &uri, limit, titles).await, expected, "{title} by {limit}");
        }
    }
    // A collection's orders, asked of a smart one.
    let uri = s.smart("By Year", json!({ "by": "year" }), None).await;
    for sort in ["release", "title", "added"] {
        let sorted = with(&uri, &format!("sort={sort}"));
        let whole = s.all("owner", &sorted, 200, titles).await;
        assert_eq!(whole.len(), 14);
        assert_eq!(s.all("owner", &sorted, 3, titles).await, whole, "{sort}");
    }
    let by_title = s.all("owner", &with(&uri, "sort=title"), 4, titles).await;
    assert_eq!(by_title, by(|_| None, false));
}

#[tokio::test]
async fn a_smart_collections_pages_hold_as_works_come_and_go() {
    let s = server().await;
    let uri = s.smart("Old First", json!({ "by": "year" }), None).await;
    let before = by(year, false);
    let first = s.page("owner", &uri, 4, None).await;
    let seen = titles(&first);
    assert_eq!(seen, before[..4]);
    // The film the page ends on goes, as does one not yet seen; one comes
    // before the page's end and one after it.
    let (anchor, unseen) = (seen[3].clone(), before[9].clone());
    s.gone(&anchor).await;
    s.gone(&unseen).await;
    s.film((30, "Aardvark", None, None, 1), MOVIES).await;
    s.film((31, "Sunset Boulevard", Some(1950), Some(8.3), 1), MOVIES).await;
    s.film((32, "Tenet", Some(2020), Some(7.3), 1), MOVIES).await;
    let rest = s.rest("owner", &uri, 4, Some(first["next"].as_str().unwrap().to_owned()), titles).await;
    let mut all = seen.clone();
    all.extend(rest.iter().cloned());
    once(&all);
    let kept: Vec<String> = before.iter().filter(|t| **t != unseen).cloned().collect();
    assert_eq!(all.iter().filter(|t| kept.contains(t)).cloned().collect::<Vec<_>>(), kept);
    assert!(!all.contains(&unseen));
    // Aardvark sorts before the place (no year, by title first), Sunset
    // Boulevard and Tenet after it.
    assert!(!rest.contains(&"Aardvark".to_owned()), "{rest:?}");
    assert!(rest.contains(&"Sunset Boulevard".to_owned()) && rest.contains(&"Tenet".to_owned()), "{rest:?}");
    // The count follows.
    assert_eq!(s.page("owner", &uri, 1, None).await["total"], 15);
}

#[tokio::test]
async fn a_rules_limit_holds_across_pages_and_a_shuffle_pages_without_doubles() {
    let s = server().await;
    // The best five, in the rule's order and in another.
    let uri = s.smart("Top Five", json!({ "by": "audience_rating", "descending": true }), Some(5)).await;
    let best = by(rating, true)[..5].to_vec();
    assert_eq!(best, strings(&["Inception", "Alien", "Casablanca", "Psycho", "Memento"]));
    for limit in [1, 2, 4] {
        assert_eq!(s.all("owner", &uri, limit, titles).await, best, "by {limit}");
        assert_eq!(s.page("owner", &uri, limit, None).await["total"], 5);
    }
    let mut by_title = best.clone();
    by_title.sort_by_key(|t| catalog::sort_title(t));
    assert_eq!(s.all("owner", &with(&uri, "sort=title"), 2, titles).await, by_title);
    let last = s.page("owner", &with(&uri, "sort=added"), 2, None).await;
    assert_eq!(last["total"], 5);

    // The day's shuffle, page by page: each once.
    let uri = s.smart("Any Order", json!({ "by": "random" }), None).await;
    let whole = s.all("owner", &uri, 200, titles).await;
    assert_eq!(whole.len(), 14);
    for limit in [1, 3, 5] {
        let paged = s.all("owner", &uri, limit, titles).await;
        once(&paged);
        assert_eq!(paged, whole, "by {limit}");
    }
    // A shuffled rule with a limit keeps it.
    let uri = s.smart("Any Three", json!({ "by": "random" }), Some(3)).await;
    let paged = s.all("owner", &uri, 2, titles).await;
    assert_eq!(paged.len(), 3);
    once(&paged);
}

#[tokio::test]
async fn a_librarys_collections_page_in_each_order_with_ties_and_a_search() {
    let s = server().await;
    let list = format!("/api/v1/libraries/{MOVIES}/collections");
    // Three at a time: ties on when each was made.
    let groups =
        [["Night Owls", "Autumn", "Late Night"], ["Morning", "Night Shift", "Noon"], ["Dawn", "Night Train", "Dusk"]];
    let mut made = std::collections::HashMap::new();
    for group in groups {
        s.clock.advance(Duration::from_secs(60));
        for title in group {
            let uri = s.collection(MOVIES, json!({ "title": title, "works": [id("Heat")] })).await;
            made.insert(title, uri.trim_end_matches("/works").to_owned());
        }
    }
    // Two changed at once, later: ties on when each was changed.
    s.clock.advance(Duration::from_secs(60));
    for title in ["Noon", "Autumn"] {
        s.ok("owner", Method::PATCH, &made[title], Some(json!({ "summary": "Changed." }))).await;
    }
    let alphabetical = |titles: &[&str]| {
        let mut sorted = strings(titles);
        sorted.sort_by_key(|t| catalog::sort_title(t));
        sorted
    };
    let by_title = alphabetical(&groups.concat());
    let mut added = Vec::new();
    for group in groups.iter().rev() {
        added.extend(alphabetical(group));
    }
    let mut updated = strings(&["Autumn", "Noon"]);
    updated.extend(added.iter().filter(|t| !["Autumn", "Noon"].contains(&t.as_str())).cloned());
    for (sort, expected) in [("title", &by_title), ("added", &added), ("updated", &updated)] {
        let sorted = with(&list, &format!("sort={sort}"));
        assert_eq!(&s.all("owner", &sorted, 200, titles).await, expected, "{sort}");
        for limit in [1, 2, 4] {
            assert_eq!(&s.all("owner", &sorted, limit, titles).await, expected, "{sort} by {limit}");
        }
    }
    assert_eq!(s.all("owner", &list, 2, titles).await, by_title, "by title unless asked");
    // A search, a page at a time.
    let nights = strings(&["Late Night", "Night Owls", "Night Shift", "Night Train"]);
    for limit in [1, 2, 3] {
        assert_eq!(s.all("sam", &with(&list, "q=night"), limit, titles).await, nights, "by {limit}");
    }
    assert_eq!(s.all("sam", &with(&list, "q=night&sort=added"), 1, titles).await.len(), 4);

    // One the page ends on goes, and others come before and after it.
    let first = s.page("owner", &list, 3, None).await;
    let seen = titles(&first);
    assert_eq!(seen, by_title[..3]);
    assert_eq!(s.status("owner", Method::DELETE, &made[seen[2].as_str()], None).await, StatusCode::NO_CONTENT);
    for title in ["Aaa", "Zzz"] {
        s.collection(MOVIES, json!({ "title": title, "works": [id("Heat")] })).await;
    }
    let rest = s.rest("owner", &list, 3, Some(first["next"].as_str().unwrap().to_owned()), titles).await;
    let mut all = seen.clone();
    all.extend(rest.iter().cloned());
    once(&all);
    assert_eq!(all[..all.len() - 1], by_title[..], "each there throughout, once");
    assert_eq!(all.last().map(String::as_str), Some("Zzz"));

    // Those with nothing for the kid are passed over, and pages stay full.
    s.limit_the_kid().await;
    for title in ["Fright Night", "Night Terrors"] {
        s.collection(MOVIES, json!({ "title": title, "works": [id("Alien"), id("Jaws")] })).await;
    }
    let kids = s.all("kid", &list, 2, titles).await;
    assert!(!kids.iter().any(|t| t.starts_with("Fright") || t.ends_with("Terrors")), "{kids:?}");
    assert_eq!(kids, s.all("kid", &list, 200, titles).await);
    assert_eq!(s.all("sam", &list, 2, titles).await.len(), kids.len() + 2);
    assert_eq!(s.all("kid", &with(&list, "q=night"), 1, titles).await, nights);
}

#[tokio::test]
async fn a_playlist_pages_and_moves_as_it_is_seen() {
    let s = server().await;
    let films = ["Alien", "Arrival", "Brazil", "Casablanca", "Dune", "Heat", "Inception", "Jaws"];
    let (playlist, entries) = s.playlist("sam", "Sunday", &films).await;
    let uri = format!("/api/v1/playlists/{playlist}/entries");
    let entry = |title: &str| entries[films.iter().position(|f| *f == title).unwrap()].clone();
    let to = |title: &str| format!("{uri}/{}/position", entry(title));
    assert_eq!(s.all("sam", &uri, 3, entry_titles).await, strings(&films));

    // Page one loaded, Heat is moved after the last of it: the next page
    // starts with it.
    let first = s.page("sam", &uri, 3, None).await;
    assert_eq!(first["total"], 8);
    assert_eq!(entry_titles(&first), ["Alien", "Arrival", "Brazil"]);
    let after_brazil = json!({ "after": entry("Brazil") });
    assert_eq!(s.status("sam", Method::PUT, &to("Heat"), Some(after_brazil)).await, StatusCode::NO_CONTENT);
    let second = s.page("sam", &uri, 3, first["next"].as_str()).await;
    assert_eq!(entry_titles(&second), ["Heat", "Casablanca", "Dune"]);
    // Jaws to the top.
    assert_eq!(s.status("sam", Method::PUT, &to("Jaws"), Some(json!({ "index": 0 }))).await, StatusCode::NO_CONTENT);
    let order = ["Jaws", "Alien", "Arrival", "Brazil", "Heat", "Casablanca", "Dune", "Inception"];
    assert_eq!(s.all("sam", &uri, 3, entry_titles).await, strings(&order));
    // After itself, it stays; after an entry there isn't, or with both or
    // neither of `index` and `after`, it's refused.
    let itself = json!({ "after": entry("Jaws") });
    assert_eq!(s.status("sam", Method::PUT, &to("Jaws"), Some(itself)).await, StatusCode::NO_CONTENT);
    assert_eq!(s.all("sam", &uri, 8, entry_titles).await, strings(&order));
    let nowhere = json!({ "after": Uuid::from_u128(999) });
    assert_eq!(s.status("sam", Method::PUT, &to("Jaws"), Some(nowhere)).await, StatusCode::NOT_FOUND);
    for body in [json!({ "index": 0, "after": entry("Dune") }), json!({})] {
        assert_eq!(s.status("sam", Method::PUT, &to("Jaws"), Some(body)).await, StatusCode::BAD_REQUEST);
    }

    // The entry a page ends on moved on: the next page starts after it,
    // where it is now.
    let first = s.page("sam", &uri, 3, None).await;
    assert_eq!(entry_titles(&first), ["Jaws", "Alien", "Arrival"]);
    let after_dune = json!({ "after": entry("Dune") });
    assert_eq!(s.status("sam", Method::PUT, &to("Arrival"), Some(after_dune)).await, StatusCode::NO_CONTENT);
    let next = s.page("sam", &uri, 3, first["next"].as_str()).await;
    assert_eq!(entry_titles(&next), ["Inception"]);
    assert!(next.get("next").is_none());
    // Moved back: the next page starts after it again.
    let after_alien = json!({ "after": entry("Alien") });
    assert_eq!(s.status("sam", Method::PUT, &to("Arrival"), Some(after_alien)).await, StatusCode::NO_CONTENT);
    let next = s.page("sam", &uri, 3, first["next"].as_str()).await;
    assert_eq!(entry_titles(&next), ["Brazil", "Heat", "Casablanca"]);

    // The entry a page ends on taken out: the next starts where it was.
    let first = s.page("sam", &uri, 3, None).await;
    assert_eq!(entry_titles(&first), ["Jaws", "Alien", "Arrival"]);
    let gone = format!("{uri}/{}", entry("Arrival"));
    assert_eq!(s.status("sam", Method::DELETE, &gone, None).await, StatusCode::NO_CONTENT);
    let rest = s.rest("sam", &uri, 3, first["next"].as_str().map(str::to_owned), entry_titles).await;
    assert_eq!(rest, ["Brazil", "Heat", "Casablanca", "Dune", "Inception"]);
    // Entries put in at the top or the end: those after the place come.
    let first = s.page("sam", &uri, 2, None).await;
    s.ok("sam", Method::POST, &uri, Some(json!({ "works": [id("Nope")], "at": 0 }))).await;
    s.ok("sam", Method::POST, &uri, Some(json!({ "works": [id("Ronin")] }))).await;
    let rest = s.rest("sam", &uri, 2, first["next"].as_str().map(str::to_owned), entry_titles).await;
    assert_eq!(rest, ["Brazil", "Heat", "Casablanca", "Dune", "Inception", "Ronin"]);

    // 50 unless asked: a work twice is two entries.
    let many: Vec<&str> = FILMS.iter().map(|f| f.1).cycle().take(55).collect();
    let (long, _) = s.playlist("sam", "Long", &many).await;
    let long = format!("/api/v1/playlists/{long}/entries");
    let first = s.ok("sam", Method::GET, &long, None).await;
    assert_eq!((first["items"].as_array().unwrap().len(), first["total"].as_i64()), (50, Some(55)));
    let next =
        s.ok("sam", Method::GET, &with(&long, &format!("after={}", first["next"].as_str().unwrap())), None).await;
    assert_eq!(next["items"].as_array().unwrap().len(), 5);
    assert!(next.get("next").is_none());
    let all = s.all("sam", &long, 7, |page| {
        page["items"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().to_owned()).collect()
    });
    let all = all.await;
    assert_eq!(all.len(), 55);
    once(&all);
}

#[tokio::test]
async fn a_smart_playlist_pages_through_its_rule() {
    let s = server().await;
    let rule = json!({ "version": 1, "kind": "movie", "match": { "all": [] },
                       "sort": { "by": "year", "descending": true }, "limit": 9 });
    let made = s.ok("sam", Method::POST, "/api/v1/playlists", Some(json!({ "title": "Newest", "rule": rule }))).await;
    let uri = format!("/api/v1/playlists/{}/entries", made["id"].as_str().unwrap());
    // Everywhere the profile sees: Kids Movies' too.
    let everywhere: Vec<Film> = FILMS.iter().chain(&KIDS_FILMS).copied().collect();
    let expected = by_in(&everywhere, year, true)[..9].to_vec();
    for limit in [1, 2, 4] {
        assert_eq!(s.all("sam", &uri, limit, entry_titles).await, expected, "by {limit}");
    }
    assert_eq!(s.page("sam", &uri, 2, None).await["total"], 9);
}

#[tokio::test]
async fn a_librarys_box_sets_and_works_page_as_they_come_and_go() {
    let s = server().await;
    let sets = [
        ("Echo", ["Alien", "Psycho"]),
        ("Alpha", ["Arrival", "Brazil"]),
        ("Delta", ["Casablanca", "Dune"]),
        ("Charlie", ["Heat", "Inception"]),
        ("Bravo", ["Jaws", "Memento"]),
        ("Foxtrot", ["Nope", "Ronin"]),
    ];
    let mut ids = std::collections::HashMap::new();
    for (n, (name, films)) in sets.iter().enumerate() {
        ids.insert(*name, s.box_set(u128::try_from(n).unwrap(), name, films).await);
    }
    let uri = format!("/api/v1/libraries/{MOVIES}/box-sets");
    let expected = strings(&["Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot"]);
    assert_eq!(s.page("owner", &uri, 200, None).await["total"], 6);
    for limit in [1, 2, 4, 200] {
        assert_eq!(s.all("owner", &uri, limit, names).await, expected, "by {limit}");
    }
    // The set a page ends on goes, as does one not yet seen; one comes
    // before the place and one after.
    let first = s.page("owner", &uri, 2, None).await;
    assert_eq!(names(&first), ["Alpha", "Bravo"]);
    let mut tx = s.db.write().await.unwrap();
    for name in ["Bravo", "Delta"] {
        sqlx::query("DELETE FROM work_box_sets WHERE value = (SELECT provider_id FROM box_sets WHERE id = ?1)")
            .bind(ids[name])
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    s.box_set(10, "Aardvark", &["Se7en", "Zodiac"]).await;
    s.box_set(11, "Golf", &["Casablanca", "Dune"]).await;
    let rest = s.rest("owner", &uri, 2, first["next"].as_str().map(str::to_owned), names).await;
    assert_eq!(rest, ["Charlie", "Echo", "Foxtrot", "Golf"]);
    // A set the kid sees too little of is passed over, pages staying full.
    s.limit_the_kid().await;
    let kids = s.all("kid", &uri, 1, names).await;
    assert_eq!(kids, ["Aardvark", "Alpha", "Charlie", "Foxtrot", "Golf"], "Echo is all Scary");
    assert_eq!(s.page("kid", &uri, 1, None).await["total"], 5);

    // A library's works, by title, as they come and go.
    let works = format!("/api/v1/libraries/{MOVIES}/works");
    let whole = s.all("owner", &works, 200, titles).await;
    assert_eq!(s.all("owner", &works, 3, titles).await, whole);
    let first = s.page("owner", &works, 3, None).await;
    let seen = titles(&first);
    s.gone(&seen[2]).await;
    s.film((40, "Aaa", Some(2000), None, 1), MOVIES).await;
    s.film((41, "Zzz", Some(2000), None, 1), MOVIES).await;
    let rest = s.rest("owner", &works, 3, first["next"].as_str().map(str::to_owned), titles).await;
    let mut all = seen.clone();
    all.extend(rest);
    once(&all);
    let mut expected = whole.clone();
    expected.push("Zzz".into());
    assert_eq!(all, expected);
}

#[tokio::test]
async fn every_list_takes_a_limit_from_one_to_two_hundred() {
    let s = server().await;
    let manual = s.collection(MOVIES, json!({ "title": "Mine", "works": [id("Heat"), id("Nope")] })).await;
    let smart = s.smart("Old First", json!({ "by": "year" }), None).await;
    let (playlist, _) = s.playlist("sam", "Sunday", &["Heat", "Nope"]).await;
    s.box_set(1, "Pair", &["Heat", "Nope"]).await;
    let lists = [
        manual,
        smart,
        format!("/api/v1/playlists/{playlist}/entries"),
        format!("/api/v1/libraries/{MOVIES}/collections"),
        format!("/api/v1/libraries/{MOVIES}/box-sets"),
        format!("/api/v1/libraries/{MOVIES}/works"),
    ];
    for list in &lists {
        for limit in ["1", "200"] {
            s.ok("sam", Method::GET, &with(list, &format!("limit={limit}")), None).await;
        }
        s.ok("sam", Method::GET, list, None).await;
        for limit in ["0", "201", "-1", "99999999999"] {
            assert_eq!(s.refused("sam", &with(list, &format!("limit={limit}"))).await, BAD_LIMIT, "{list} {limit}");
        }
    }
}

#[tokio::test]
async fn a_place_another_list_made_or_none_made_is_refused() {
    let s = server().await;
    let all: Vec<Uuid> = FILMS.iter().map(|f| Uuid::from_u128(f.0)).collect();
    let manual = s.collection(MOVIES, json!({ "title": "Mine", "works": all })).await;
    let other = s.collection(MOVIES, json!({ "title": "Other", "works": all })).await;
    let smart = s.smart("Old First", json!({ "by": "year" }), None).await;
    let (playlist, _) = s.playlist("sam", "Sunday", &["Heat", "Nope", "Dune"]).await;
    let entries = format!("/api/v1/playlists/{playlist}/entries");
    let list = format!("/api/v1/libraries/{MOVIES}/collections");
    for title in ["A", "B"] {
        s.collection(MOVIES, json!({ "title": title, "works": [id("Heat")] })).await;
    }
    s.box_set(1, "One", &["Heat", "Nope"]).await;
    s.box_set(2, "Two", &["Dune", "Jaws"]).await;
    let sets = format!("/api/v1/libraries/{MOVIES}/box-sets");
    let next = async |who: &str, uri: &str| s.page(who, uri, 1, None).await["next"].as_str().unwrap().to_owned();
    let by_title = next("owner", &with(&manual, "sort=title")).await;
    let custom = next("owner", &manual).await;
    let rule = next("owner", &smart).await;
    let rule_by_title = next("owner", &with(&smart, "sort=title")).await;
    let entry = next("sam", &entries).await;
    let collections = next("owner", &list).await;
    let set = next("owner", &sets).await;

    let refused = [
        // Not a place at all.
        (manual.clone(), "zz".to_owned()),
        (manual.clone(), "abc".to_owned()),
        (manual.clone(), String::new()),
        (manual.clone(), "0".repeat(32)),
        (entries.clone(), "0".repeat(31)),
        (list.clone(), "nope".to_owned()),
        (sets.clone(), "0".repeat(33)),
        // A place in another order.
        (with(&manual, "sort=release"), by_title.clone()),
        (manual.clone(), by_title.clone()),
        (with(&smart, "sort=added"), rule_by_title.clone()),
        (with(&smart, "sort=title"), rule.clone()),
        (with(&list, "sort=added"), collections.clone()),
        // A place in another kind of list.
        (smart.clone(), custom.clone()),
        (manual.clone(), rule.clone()),
        (manual.clone(), entry.clone()),
        (entries.clone(), custom.clone()),
        (entries.clone(), rule.clone()),
        (list.clone(), custom.clone()),
        (manual.clone(), collections.clone()),
        (sets.clone(), collections.clone()),
        (list.clone(), set.clone()),
        (manual.clone(), set.clone()),
    ];
    for (uri, after) in refused {
        let who = if uri.contains("playlists") { "sam" } else { "owner" };
        assert_eq!(s.refused(who, &with(&uri, &format!("after={after}"))).await, BAD_AFTER, "{uri} after {after}");
    }
    // A place in one manual collection, in the same order, reads in another.
    let page = s.page("owner", &with(&other, "sort=title"), 2, Some(&by_title)).await;
    assert_eq!(titles(&page), by(|_| None, false)[1..3]);
    // A rule's place is one in its order: once the rule sorts otherwise, it isn't.
    assert_eq!(titles(&s.page("owner", &smart, 1, Some(&rule)).await), by(year, false)[1..2]);
    let collection = smart.trim_end_matches("/works");
    let resorted = json!({ "version": 1, "kind": "movie", "match": { "all": [] },
                           "sort": { "by": "year", "descending": true } });
    s.ok("owner", Method::PATCH, collection, Some(json!({ "rule": resorted }))).await;
    assert_eq!(s.refused("owner", &with(&smart, &format!("after={rule}"))).await, BAD_AFTER);
}

#[tokio::test]
async fn a_place_never_shows_what_the_profile_may_not_see() {
    let s = server().await;
    s.limit_the_kid().await;
    let scary = |seen: &[String]| seen.iter().any(|t| SCARY.contains(&t.as_str()));
    // Sam's page ends on Alien, which the kid doesn't see.
    let chosen: Vec<Uuid> = ["Heat", "Alien", "Nope", "Jaws", "Dune", "Psycho", "Ronin"].map(id).to_vec();
    let manual = s.collection(MOVIES, json!({ "title": "Mixed", "works": chosen })).await;
    let sams = s.page("sam", &manual, 2, None).await;
    assert_eq!(titles(&sams), ["Heat", "Alien"]);
    let kids = s.page("kid", &manual, 200, sams["next"].as_str()).await;
    assert_eq!(titles(&kids), ["Nope", "Dune", "Ronin"]);
    assert_eq!(kids["total"], 4);
    assert_eq!(s.all("kid", &manual, 1, titles).await, ["Heat", "Nope", "Dune", "Ronin"]);
    // By release, from Sam's place on Psycho.
    let by_release = with(&manual, "sort=release");
    let sams = s.page("sam", &by_release, 1, None).await;
    assert_eq!(titles(&sams), ["Psycho"]);
    let kids = s.rest("kid", &by_release, 2, sams["next"].as_str().map(str::to_owned), titles).await;
    assert_eq!(kids, ["Heat", "Ronin", "Dune", "Nope"]);

    // A smart one's, from Sam's place on Jaws.
    let smart = s.smart("Old First", json!({ "by": "year" }), None).await;
    let sams = s.all("sam", &smart, 200, titles).await;
    let at = sams.iter().position(|t| t == "Jaws").unwrap();
    let place = s.page("sam", &smart, u32::try_from(at + 1).unwrap(), None).await;
    let kids = s.rest("kid", &smart, 3, place["next"].as_str().map(str::to_owned), titles).await;
    let expected: Vec<String> = sams[at + 1..].iter().filter(|t| !SCARY.contains(&t.as_str())).cloned().collect();
    assert_eq!(kids, expected);
    assert!(!scary(&s.all("kid", &smart, 2, titles).await));

    // The library's works, from Sam's place on Psycho.
    let works = format!("/api/v1/libraries/{MOVIES}/works");
    let sams = s.all("sam", &works, 200, titles).await;
    let at = sams.iter().position(|t| t == "Psycho").unwrap();
    let place = s.page("sam", &works, u32::try_from(at + 1).unwrap(), None).await;
    let kids = s.rest("kid", &works, 2, place["next"].as_str().map(str::to_owned), titles).await;
    assert_eq!(kids, ["Ronin", "Se7en", "Zodiac"]);

    // A library the kid doesn't see answers as none, whatever the place.
    let hidden = s.collection(KIDS, json!({ "title": "Cartoons", "works": [id("Cars"), id("Up")] })).await;
    s.box_set(1, "Pixar", &["Cars", "Up"]).await;
    let theirs = s.page("sam", &hidden, 1, None).await;
    assert_eq!(titles(&theirs), ["Cars"]);
    let after = theirs["next"].as_str().unwrap();
    for uri in [
        hidden.clone(),
        format!("/api/v1/libraries/{KIDS}/works"),
        format!("/api/v1/libraries/{KIDS}/box-sets"),
        format!("/api/v1/libraries/{KIDS}/collections"),
    ] {
        assert_eq!(s.status("kid", Method::GET, &uri, None).await, StatusCode::NOT_FOUND, "{uri}");
        // A place of another list's shape is refused before the library is
        // looked at: either way, nothing.
        let uri = with(&uri, &format!("after={after}"));
        let status = s.status("kid", Method::GET, &uri, None).await;
        assert!([StatusCode::NOT_FOUND, StatusCode::BAD_REQUEST].contains(&status), "{uri}: {status}");
    }
    // Its place, used in a collection the kid does see, shows only that
    // collection's works.
    let page = s.page("kid", &manual, 200, Some(after)).await;
    assert!(page["items"].as_array().unwrap().iter().all(|w| w["title"] != "Cars" && w["title"] != "Up"), "{page}");
    assert!(!scary(&titles(&page)));

    // Another profile's playlist is none of the kid's, from any place.
    let (sams_list, sams_entries) = s.playlist("sam", "Sam's", &["Alien", "Psycho", "Heat", "Cars"]).await;
    let sams_uri = format!("/api/v1/playlists/{sams_list}/entries");
    let place = s.page("sam", &sams_uri, 1, None).await["next"].as_str().unwrap().to_owned();
    assert_eq!(s.status("kid", Method::GET, &sams_uri, None).await, StatusCode::NOT_FOUND);
    let forged = with(&sams_uri, &format!("after={place}"));
    assert_eq!(s.status("kid", Method::GET, &forged, None).await, StatusCode::NOT_FOUND);
    // Sam's place, used in the kid's own, shows the kid's entries only:
    // one naming Sam's entry reads only its place.
    let (kids_list, kids_entries) = s.playlist("kid", "Kid's", &["Heat", "Nope", "Dune"]).await;
    let kids_uri = format!("/api/v1/playlists/{kids_list}/entries");
    let page = s.page("kid", &kids_uri, 200, Some(&place)).await;
    let listed: Vec<String> =
        page["items"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().to_owned()).collect();
    assert!(listed.iter().all(|e| kids_entries.contains(e)), "{page}");
    assert!(!listed.iter().any(|e| sams_entries.contains(e)));
    // From the place Sam's entry had: the kid's from there.
    let after: Vec<String> = entry_titles(&page);
    assert!(after.len() >= 2 && strings(&["Heat", "Nope", "Dune"]).ends_with(&after), "{after:?}");
    assert_eq!(page["total"], 3);
    // The kid can't move an entry of its own after one of Sam's.
    let uri = format!("{kids_uri}/{}/position", kids_entries[0]);
    let after_sams = json!({ "after": sams_entries[2] });
    assert_eq!(s.status("kid", Method::PUT, &uri, Some(after_sams)).await, StatusCode::NOT_FOUND);
    // Sam's own list leaves out nothing of Sam's; the kid's place in it
    // shows nothing of the kid's.
    let kids_place = s.page("kid", &kids_uri, 1, None).await["next"].as_str().unwrap().to_owned();
    let page = s.page("sam", &sams_uri, 200, Some(&kids_place)).await;
    let listed: Vec<String> =
        page["items"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().to_owned()).collect();
    assert!(listed.iter().all(|e| sams_entries.contains(e)), "{page}");
}

#[tokio::test]
async fn library_bars_follow_access_filters_and_both_paging_directions() {
    let s = server().await;
    let works = format!("/api/v1/libraries/{MOVIES}/works");
    let letters = format!("/api/v1/libraries/{MOVIES}/letters");
    let get = async |path: String| s.ok("sam", Method::GET, &path, None).await;
    for descending in [false, true] {
        for sort in catalog::RULE_SORTS {
            let path = format!("{works}?sort={sort}&descending={descending}");
            let all = s.all("sam", &path, 200, titles).await;
            assert_eq!(all.len(), FILMS.len());
            assert_eq!(s.all("sam", &path, 3, titles).await, all, "{sort}");
            if *sort == "year" {
                assert_eq!(all, by(year, descending));
            }
            if *sort == "audience_rating" {
                assert_eq!(all, by(rating, descending));
            }
        }
    }
    // Counts cover the same visible set even on a small page, in any order.
    for sort in catalog::RULE_SORTS {
        let query = format!("sort={sort}&descending=true");
        let mut both = get(format!("{works}?{query}&limit=2&include_stops=true")).await;
        let stops = both.as_object_mut().unwrap().remove("stops").unwrap();
        assert_eq!(stops, get(format!("{letters}?{query}")).await, "{sort}");
        assert_eq!(both, get(format!("{works}?{query}&limit=2")).await);
    }
    let years = get(format!("{letters}?sort=released&descending=true")).await;
    assert_eq!(years[0], json!({"value":"2022","count":1}));
    assert!(years.as_array().unwrap().contains(&json!({"value":"1995","count":3})));
    let page = get(format!("{works}?sort=released&descending=true&from=1995-06-01&limit=2&include_stops=true")).await;
    assert_eq!(page["stops"], years);
    assert_eq!(titles(&page), ["Heat", "Ronin"]);
    assert_eq!(page["total"], 14);
    let previous = page["previous"].as_str().unwrap();
    let earlier = get(format!("{works}?sort=released&descending=true&before={previous}&limit=2")).await;
    assert_eq!(titles(&earlier), ["Arrival", "Inception"]);
    assert_eq!(earlier["start"], 2);
    assert!(earlier.get("stops").is_none());
    let next = earlier["next"].as_str().unwrap();
    assert_eq!(
        titles(&get(format!("{works}?sort=released&descending=true&after={next}&limit=2")).await),
        titles(&page)
    );
    for (n, title) in [(60, "The Écho"), (61, "9 Lives"), (62, "東京")] {
        s.film((n, title, Some(2024), None, 1), MOVIES).await;
    }
    let bar = get(letters.clone()).await;
    assert_eq!(get(format!("{works}?include_stops=true&limit=1")).await["stops"], bar);
    assert_eq!(bar[0], json!({"value":"#","count":2}));
    assert_eq!(bar[5], json!({"value":"E","count":1}));
    assert_eq!(bar[6], json!({"value":"F","count":0}));
    assert_eq!(titles(&get(format!("{works}?from=E&limit=2")).await), ["The Écho", "Heat"]);
    assert_eq!(titles(&get(format!("{works}?from=E&descending=true&limit=2")).await), ["The Écho", "Dune"]);
    assert_eq!(titles(&get(format!("{works}?from=%23&limit=2")).await), ["9 Lives", "東京"]);
    s.limit_the_kid().await;
    let kid = s.ok("kid", Method::GET, &letters, None).await;
    assert_eq!(s.ok("kid", Method::GET, &format!("{works}?include_stops=true"), None).await["stops"], kid);
    assert_eq!(kid[1]["count"], 1);
    assert_eq!(kid[10]["count"], 0);
    let filtered = get(format!("{letters}?genre=Absent")).await;
    assert_eq!(get(format!("{works}?genre=Absent&include_stops=true")).await["stops"], filtered);
    assert!(filtered.as_array().unwrap().iter().all(|s| s["count"] == 0));
    for query in [
        "include_stops=maybe",
        "sort=unknown",
        "from=AA",
        "sort=duration&from=1995",
        "sort=added&from=2001-02-29",
        "from=A&after=x",
        "before=bad",
    ] {
        assert_eq!(s.status("sam", Method::GET, &format!("{works}?{query}"), None).await, StatusCode::BAD_REQUEST);
    }
}
