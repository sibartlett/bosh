//! The profile's My List and its own ratings (catalog.md#peoples-data): a
//! work put in and taken out, listed the latest added first a page at a
//! time and on Home, limits keeping a work out of the list and its count,
//! a rating set and cleared, and the changes on the event stream.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{DataField, NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

/// The owner, an administrator.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// A member's main profile, with no limits.
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// Another profile of Sam's account: the one limited.
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };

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
    _media: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: catalog::Catalog,
    api: Api,
}

const TITLES: [&str; 3] = ["Heat (1995)", "Alien (1979)", "Arrival (2016)"];

/// A movie library with Heat, Alien and Arrival, and Sam's household.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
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
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    for title in TITLES {
        std::fs::write(media.path().join(format!("{title}.mkv")), title.as_bytes()).unwrap();
    }
    let library = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let location = library.locations[0].id;
    scan::Scanner::new(context.clone(), catalog.clone(), connections.clone()).scan(location, || false).await.unwrap();
    let mut tx = db.write().await.unwrap();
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
    Server { _dir: dir, _media: media, db, clock, catalog, api }
}

impl Server {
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
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    async fn work(&self, title: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM works WHERE title = ?1").bind(title).fetch_one(self.db.read()).await.unwrap()
    }

    /// Puts `work` in `who`'s My List, or takes it out, a minute after the
    /// last change.
    async fn list(&self, who: &str, work: Uuid, listed: bool) -> Value {
        self.clock.advance(Duration::from_secs(60));
        let uri = format!("/api/v1/works/{work}/my-list");
        self.ok(who, Method::PUT, &uri, Some(json!({ "listed": listed }))).await
    }

    async fn titles(&self, who: &str, uri: &str) -> (Vec<String>, Value) {
        let page = self.ok(who, Method::GET, uri, None).await;
        let titles =
            page["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect();
        (titles, page)
    }

    async fn home_list(&self, who: &str) -> Option<Vec<String>> {
        let home = self.ok(who, Method::GET, "/api/v1/home", None).await;
        home["rows"].as_array().unwrap().iter().find(|r| r["kind"] == "my_list").map(|row| {
            assert_eq!(row["title"], "My List");
            row["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
        })
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn my_list_lists_the_latest_added_first_a_page_at_a_time() {
    let s = server().await;
    let (heat, alien, arrival) = (s.work("Heat").await, s.work("Alien").await, s.work("Arrival").await);
    assert_eq!(s.home_list("sam").await, None, "an empty My List leaves Home");
    assert_eq!(s.list("sam", heat, true).await, json!({ "listed": true, "was_listed": false }));
    s.list("sam", alien, true).await;
    s.list("sam", arrival, true).await;
    // Put in again: still where it was.
    assert_eq!(s.list("sam", heat, true).await, json!({ "listed": true, "was_listed": true }));

    let (titles, first) = s.titles("sam", "/api/v1/my-list?limit=2").await;
    assert_eq!(titles, ["Arrival", "Alien"]);
    assert_eq!(first["total"], 3);
    assert_eq!(first["items"][0]["in_my_list"], true);
    let next = first["next"].as_str().unwrap();
    let (titles, last) = s.titles("sam", &format!("/api/v1/my-list?limit=2&after={next}")).await;
    assert_eq!(titles, ["Heat"]);
    assert!(last.get("next").is_none());
    assert_eq!(s.home_list("sam").await.unwrap(), ["Arrival", "Alien", "Heat"]);

    // Taken out, and Undo puts it back as newest.
    assert_eq!(s.list("sam", alien, false).await, json!({ "listed": false, "was_listed": true }));
    assert_eq!(s.titles("sam", "/api/v1/my-list").await.0, ["Arrival", "Heat"]);
    s.list("sam", alien, true).await;
    assert_eq!(s.titles("sam", "/api/v1/my-list").await.0, ["Alien", "Arrival", "Heat"]);

    // The work's page says it's in My List; another profile's list is its own.
    let page = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}"), None).await;
    assert_eq!(page["in_my_list"], true);
    assert_eq!(s.titles("owner", "/api/v1/my-list").await.0, Vec::<String>::new());
    let page = s.ok("owner", Method::GET, &format!("/api/v1/works/{heat}"), None).await;
    assert_eq!(page["in_my_list"], false);

    for bad in ["?limit=0", "?limit=201", "?after=nope", "?after=1.x"] {
        let response = s.send("sam", Method::GET, &format!("/api/v1/my-list{bad}"), None).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn a_work_the_profile_may_not_see_is_never_listed_or_counted() {
    let s = server().await;
    let (heat, alien) = (s.work("Heat").await, s.work("Alien").await);
    s.list("kid", heat, true).await;
    s.list("kid", alien, true).await;
    assert_eq!(s.titles("kid", "/api/v1/my-list").await.1["total"], 2);
    s.ok("owner", Method::PUT, &format!("/api/v1/works/{alien}/labels"), Some(json!({ "labels": ["Scary"] }))).await;
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.ok("sam", Method::PUT, &limits, Some(json!({ "hidden": ["scary"] }))).await;
    let (titles, page) = s.titles("kid", "/api/v1/my-list").await;
    assert_eq!(titles, ["Heat"]);
    assert_eq!(page["total"], 1, "nor counted");
    assert_eq!(s.home_list("kid").await.unwrap(), ["Heat"]);
    // Nor can it be put in, taken out or rated: as if there were no such work.
    for (uri, body) in [
        (format!("/api/v1/works/{alien}/my-list"), json!({ "listed": false })),
        (format!("/api/v1/works/{alien}/rating"), json!({ "rating": 4 })),
    ] {
        assert_eq!(s.send("kid", Method::PUT, &uri, Some(body)).await.status(), StatusCode::NOT_FOUND);
    }
    // Its place in the list is kept for when the limit goes.
    s.ok("sam", Method::PUT, &limits, Some(json!({ "hidden": [] }))).await;
    assert_eq!(s.titles("kid", "/api/v1/my-list").await.0, ["Alien", "Heat"]);
}

#[tokio::test]
async fn a_rating_is_set_and_cleared() {
    let s = server().await;
    let heat = s.work("Heat").await;
    let uri = format!("/api/v1/works/{heat}/rating");
    let mut changes = s.catalog.people_changes();
    assert_eq!(
        s.ok("sam", Method::PUT, &uri, Some(json!({ "rating": 9 }))).await,
        json!({ "rating": 9, "was_rating": null })
    );
    assert_eq!(changes.recv().await.unwrap().fields, [DataField::Rating]);
    let page = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}"), None).await;
    assert_eq!(page["rating"], 9);
    let listed = s.ok("sam", Method::GET, "/api/v1/libraries", None).await;
    let library = listed["items"][0]["id"].as_str().unwrap().to_owned();
    let works = s.ok("sam", Method::GET, &format!("/api/v1/libraries/{library}/works"), None).await;
    let card = works["items"].as_array().unwrap().iter().find(|w| w["title"] == "Heat").unwrap();
    assert_eq!(card["rating"], 9);
    assert_eq!(
        s.ok("sam", Method::PUT, &uri, Some(json!({ "rating": null }))).await,
        json!({ "rating": null, "was_rating": 9 })
    );
    let page = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}"), None).await;
    assert_eq!(page["rating"], Value::Null);
    // A body that isn't a rating can't be read; one out of range is the
    // catalog's refusal, as every catalog refusal is.
    for (bad, status) in [
        (json!({ "rating": 0 }), StatusCode::UNPROCESSABLE_ENTITY),
        (json!({ "rating": 11 }), StatusCode::UNPROCESSABLE_ENTITY),
        (json!({ "rating": "five" }), StatusCode::BAD_REQUEST),
        (json!([]), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(s.send("sam", Method::PUT, &uri, Some(bad.clone())).await.status(), status, "{bad}");
    }
    s.list("sam", heat, true).await;
    assert_eq!(changes.recv().await.unwrap().fields, [DataField::Rating], "the clear");
    assert_eq!(changes.recv().await.unwrap().fields, [DataField::Listed]);
}

#[tokio::test]
async fn my_list_goes_with_its_profile() {
    let s = server().await;
    let heat = s.work("Heat").await;
    s.list("kid", heat, true).await;
    s.ok("kid", Method::PUT, &format!("/api/v1/works/{heat}/rating"), Some(json!({ "rating": 3 }))).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM profiles WHERE id = ?1").bind(KID.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM work_states WHERE profile_id = ?1")
        .bind(KID.profile)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn unsigned_or_unreadable_changes_are_refused() {
    let s = server().await;
    let heat = s.work("Heat").await;
    let uri = format!("/api/v1/works/{heat}/my-list");
    let response = s.send("nobody", Method::PUT, &uri, Some(json!({ "listed": true }))).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.send("nobody", Method::GET, "/api/v1/my-list", None).await.status(), StatusCode::UNAUTHORIZED);
    let response = s.send("sam", Method::PUT, &uri, Some(json!({ "listed": "yes" }))).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let missing = format!("/api/v1/works/{}/my-list", Uuid::from_u128(99));
    let response = s.send("sam", Method::PUT, &missing, Some(json!({ "listed": true }))).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    // A body that names no rating clears nothing.
    let rating = format!("/api/v1/works/{heat}/rating");
    assert_eq!(s.send("sam", Method::PUT, &rating, Some(json!({ "rating": 8 }))).await.status(), StatusCode::OK);
    for body in [json!({}), json!({ "ratng": null })] {
        let response = s.send("sam", Method::PUT, &rating, Some(body)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let response = s.send("sam", Method::GET, &format!("/api/v1/works/{heat}"), None).await;
    assert_eq!(json(response).await["rating"], 8);
    let response = s.send("sam", Method::GET, "/api/v1/my-list?limit=500", None).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
