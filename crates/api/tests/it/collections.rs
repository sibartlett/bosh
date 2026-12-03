//! Collections, rules and playlists through the API
//! (catalog.md#collections-and-playlists): administrators make and pin a
//! collection that watchers read, a refused rule says where it's wrong,
//! and playlists are their profile's alone.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation};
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
    catalog: catalog::Catalog,
    clock: Arc<ManualClock>,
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
    Server { _dir: dir, _media: media, db, catalog, clock, api }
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

    async fn library(&self) -> Uuid {
        self.catalog.libraries().await.unwrap()[0].id
    }

    fn titles(page: &Value) -> Vec<String> {
        page["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn administrators_make_collections_and_everyone_sees_them() {
    let s = server().await;
    let library = s.library().await;
    let (heat, alien) = (s.work("Heat").await, s.work("Alien").await);
    let uri = format!("/api/v1/libraries/{library}/collections");

    // The built-in ones are there from the start, for administrators.
    let listed = s.ok("owner", Method::GET, &uri, None).await;
    let builtins: Vec<&str> =
        listed["items"].as_array().unwrap().iter().filter_map(|c| c["made"]["builtin"].as_str()).collect();
    assert_eq!(builtins.len(), 4, "{listed}");
    assert!(listed.get("categories").is_none(), "{listed}");

    // Only administrators make one.
    let new = json!({ "title": "Late Night", "works": [alien, heat], "on_home": true });
    assert_eq!(s.send("sam", Method::POST, &uri, Some(new.clone())).await.status(), StatusCode::FORBIDDEN);
    let response = s.send("owner", Method::POST, &uri, Some(new)).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let made = json(response).await;
    assert_eq!(made["count"], 2);
    assert_eq!(made["made"]["kind"], "manual");
    let id = made["id"].as_str().unwrap().to_owned();

    // A watcher reads it, without how it's made, and its works in order.
    let seen = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}"), None).await;
    assert_eq!(seen["title"], "Late Night");
    assert!(seen.get("made").is_none());
    let works = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}/works"), None).await;
    assert_eq!(Server::titles(&works), ["Alien", "Heat"]);
    let moved = s
        .send(
            "owner",
            Method::PUT,
            &format!("/api/v1/collections/{id}/works/{heat}/position"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(moved.status(), StatusCode::NO_CONTENT);
    let works = s.ok("sam", Method::GET, &format!("/api/v1/collections/{id}/works"), None).await;
    assert_eq!(Server::titles(&works), ["Heat", "Alien"]);
    let shelf = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}/collections"), None).await;
    assert_eq!(shelf.as_array().unwrap().len(), 1);

    // On Home, after the built-in Recently Added's row for the library.
    let home = s.ok("sam", Method::GET, "/api/v1/home", None).await;
    let kinds: Vec<&str> = home["rows"].as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["recently_added", "collection"], "{home}");
    assert_eq!(home["rows"][1]["title"], "Late Night");
    let rows = s.ok("owner", Method::GET, "/api/v1/rows/home", None).await;
    let order: Vec<String> =
        rows["items"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(order.len(), 2);
    let reversed = json!({ "collections": [order[1], order[0]] });
    let rows = s.ok("owner", Method::PUT, "/api/v1/rows/home", Some(reversed)).await;
    assert_eq!(rows["items"][0]["id"], id);
    let home = s.ok("sam", Method::GET, "/api/v1/home", None).await;
    assert_eq!(home["rows"][0]["kind"], "collection");

    // The library's home: its pinned rows.
    let here = s.ok("sam", Method::GET, &format!("/api/v1/libraries/{library}/home"), None).await;
    let titles: Vec<&str> = here["rows"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap()).collect();
    assert!(titles.contains(&"Recently Added"), "{here}");

    // Deleted, it's gone for everyone; its works stay.
    let gone = s.send("owner", Method::DELETE, &format!("/api/v1/collections/{id}"), None).await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);
    let missing = s.send("sam", Method::GET, &format!("/api/v1/collections/{id}"), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_refused_rule_says_where_it_is_wrong() {
    let s = server().await;
    let library = s.library().await;
    let rule = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "title", "op": "contains", "values": ["a"] },
                            { "any": [ { "field": "colour", "op": "is", "values": ["red"] } ] } ] } });
    let response =
        s.send("owner", Method::POST, "/api/v1/rules/count", Some(json!({ "rule": rule, "library": library }))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = json(response).await;
    assert_eq!(refused["details"]["condition"], json!([1, 0]));
    assert_eq!(refused["details"]["part"], "field");

    let rule = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "title", "op": "contains", "values": ["a"] } ] },
        "sort": { "by": "title" } });
    let counted = s.ok("sam", Method::POST, "/api/v1/rules/count", Some(json!({ "rule": rule.clone() }))).await;
    assert_eq!(counted["total"], 3);
    assert_eq!(Server::titles(&counted), ["Alien", "Arrival", "Heat"]);
    // Another profile, or a library's rule, is for administrators.
    let response =
        s.send("sam", Method::POST, "/api/v1/rules/count", Some(json!({ "rule": rule, "library": library }))).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // A profile that doesn't see labels can't use them.
    let labelled = json!({ "version": 1, "kind": "movie",
        "match": { "all": [ { "field": "label", "op": "is", "values": ["Kids"] } ] } });
    let response =
        s.send("kid", Method::POST, "/api/v1/playlists", Some(json!({ "title": "Mine", "rule": labelled }))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(response).await["details"]["condition"], json!([0]));
}

#[tokio::test]
async fn playlists_are_their_profiles_own() {
    let s = server().await;
    let (heat, alien, arrival) = (s.work("Heat").await, s.work("Alien").await, s.work("Arrival").await);
    let response = s
        .send("sam", Method::POST, "/api/v1/playlists", Some(json!({ "title": "Sunday", "works": [heat, alien] })))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let made = json(response).await;
    assert_eq!(made["count"], 2);
    let id = made["id"].as_str().unwrap().to_owned();
    // The same name again is refused, on its field.
    let again = s.send("sam", Method::POST, "/api/v1/playlists", Some(json!({ "title": "sunday" }))).await;
    assert_eq!(again.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let added = s
        .ok(
            "sam",
            Method::POST,
            &format!("/api/v1/playlists/{id}/entries"),
            Some(json!({ "works": [arrival], "at": 0 })),
        )
        .await;
    let arrival_entry = added["items"][0]["id"].as_str().unwrap().to_owned();
    let entries = s.ok("sam", Method::GET, &format!("/api/v1/playlists/{id}/entries"), None).await;
    let titles: Vec<&str> =
        entries["items"].as_array().unwrap().iter().map(|e| e["work"]["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Arrival", "Heat", "Alien"]);
    let moved = s
        .send(
            "sam",
            Method::PUT,
            &format!("/api/v1/playlists/{id}/entries/{arrival_entry}/position"),
            Some(json!({ "index": 9 })),
        )
        .await;
    assert_eq!(moved.status(), StatusCode::NO_CONTENT);
    let entries = s.ok("sam", Method::GET, &format!("/api/v1/playlists/{id}/entries"), None).await;
    assert_eq!(entries["items"][2]["work"]["title"], "Arrival");
    let ticks = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}/playlists"), None).await;
    assert_eq!(ticks["playlists"], json!([id]));

    // Nobody else sees it, not even the account's other profile.
    let theirs = s.send("kid", Method::GET, &format!("/api/v1/playlists/{id}"), None).await;
    assert_eq!(theirs.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.ok("kid", Method::GET, "/api/v1/playlists", None).await["items"], json!([]));

    let removed = s.send("sam", Method::DELETE, &format!("/api/v1/playlists/{id}/entries/{arrival_entry}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let gone = s.send("sam", Method::DELETE, &format!("/api/v1/playlists/{id}"), None).await;
    assert_eq!(gone.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.ok("sam", Method::GET, "/api/v1/playlists", None).await["items"], json!([]));
}

#[tokio::test]
async fn a_library_lists_its_collections_in_the_order_asked_and_finds_them_by_name() {
    let s = server().await;
    let library = s.library().await;
    let heat = s.work("Heat").await;
    let uri = format!("/api/v1/libraries/{library}/collections");
    for title in ["Zoë’s Picks", "Late Night", "Autumn Évenings"] {
        s.clock.advance(std::time::Duration::from_secs(60));
        let new = json!({ "title": title, "works": [heat] });
        assert_eq!(s.send("owner", Method::POST, &uri, Some(new)).await.status(), StatusCode::CREATED);
    }
    // A to Z unless asked, the built-in ones among them.
    let listed = s.ok("sam", Method::GET, &uri, None).await;
    let titles = Server::titles(&listed);
    assert_eq!(titles.first().map(String::as_str), Some("Autumn Évenings"), "{titles:?}");
    assert_eq!(titles.last().map(String::as_str), Some("Zoë’s Picks"), "{titles:?}");
    // Newest first.
    let added = s.ok("sam", Method::GET, &format!("{uri}?sort=added"), None).await;
    assert_eq!(Server::titles(&added)[..3], ["Autumn Évenings", "Late Night", "Zoë’s Picks"]);
    // Last changed first: Late Night, renamed, comes up.
    s.clock.advance(std::time::Duration::from_secs(60));
    let late = listed["items"].as_array().unwrap().iter().find(|c| c["title"] == "Late Night").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let renamed = s
        .send(
            "owner",
            Method::PATCH,
            &format!("/api/v1/collections/{late}"),
            Some(json!({ "title": "Late Late Night" })),
        )
        .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let updated = s.ok("sam", Method::GET, &format!("{uri}?sort=updated"), None).await;
    assert_eq!(Server::titles(&updated)[0], "Late Late Night");
    // By name, accents and case aside: a built-in one by the name people read.
    let found = s.ok("sam", Method::GET, &format!("{uri}?q=%20zoe%20"), None).await;
    assert_eq!(Server::titles(&found), ["Zoë’s Picks"]);
    let found = s.ok("owner", Method::GET, &format!("{uri}?q=recently&sort=title"), None).await;
    assert_eq!(Server::titles(&found), ["Recently Added", "Recently Released"]);
    let found = s.ok("owner", Method::GET, &format!("{uri}?q=evenings%20autumn"), None).await;
    assert!(Server::titles(&found).is_empty(), "the words as typed, in order");
    let found = s.ok("owner", Method::GET, &format!("{uri}?q=%21%21%21"), None).await;
    assert!(Server::titles(&found).is_empty(), "punctuation alone finds nothing");
    // An order there isn't, or too long a search, is refused.
    let refused = s.send("sam", Method::GET, &format!("{uri}?sort=rating"), None).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let long = "a".repeat(201);
    let refused = s.send("sam", Method::GET, &format!("{uri}?q={long}"), None).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
}
