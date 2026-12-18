//! A work's related works (catalog.md#more-like-this): TMDB's
//! recommendations here first, then its similar titles, as Home's poster
//! cards, within the profile's limits.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Related, WithoutRelated};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

/// A member's main profile, with no limits.
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// Another profile of Sam's account: the one limited.
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };

/// Signed in as the profile the request's `x-as` header names.
struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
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
    api: Api,
}

/// Each film, and its TMDB id.
const FILMS: [(&str, &str); 4] =
    [("Heat (1995)", "949"), ("Alien (1979)", "348"), ("Arrival (2016)", "329865"), ("Collateral (2004)", "1538")];

/// A movie library with four films, each with its TMDB id, and Sam's
/// household.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock, Arc::new(SeededRandom::new(3)));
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
    for (title, _) in FILMS {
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
    for (title, tmdb) in FILMS {
        let title = title.split(" (").next().unwrap();
        sqlx::query(
            "INSERT INTO work_ids (provider, kind, value, work_id)
             SELECT 'tmdb', 'movie', ?2, id FROM works WHERE title = ?1",
        )
        .bind(title)
        .bind(tmdb)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)")
        .bind(SAM.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    for (viewer, name, main) in [(SAM, "Sam", 1), (KID, "Kid", 0)] {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, 3, ?4, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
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
    Server { _dir: dir, _media: media, db, catalog, api }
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
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    async fn work(&self, title: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM works WHERE title = ?1").bind(title).fetch_one(self.db.read()).await.unwrap()
    }

    async fn related(&self, who: &str, work: Uuid, query: &str) -> Vec<String> {
        let page = self.ok(who, Method::GET, &format!("/api/v1/works/{work}/related{query}"), None).await;
        page["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
    }
}

#[tokio::test]
async fn a_works_related_works_are_tmdbs_here_in_its_order_as_cards() {
    let s = server().await;
    let heat = s.work("Heat").await;
    let related = Related {
        recommended: vec!["1538".into(), "603".into()],
        similar: vec!["329865".into(), "348".into(), "1538".into()],
        titles: Vec::new(),
    };
    let asked = WithoutRelated { id: heat, kind: "movie".into(), value: "949".into() };
    assert_eq!(s.catalog.write_related_asked("tmdb", &[(asked, related)]).await.unwrap(), 1);
    assert_eq!(s.related("sam", heat, "").await, ["Collateral", "Arrival", "Alien"]);
    assert_eq!(s.related("sam", heat, "?limit=2").await, ["Collateral", "Arrival"]);

    // In a box set with Collateral: Part of shows it, so it's left out
    // here, though TMDB recommends it.
    let collateral = s.work("Collateral").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
         VALUES (?1, 'tmdb', '7', 'Crime', 'crime', 0, 0)",
    )
    .bind(Uuid::from_u128(77))
    .execute(&mut *tx)
    .await
    .unwrap();
    for work in [heat, collateral] {
        sqlx::query("INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, 'tmdb', '7', 'Crime')")
            .bind(work)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(s.related("sam", heat, "").await, ["Arrival", "Alien"]);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM work_box_sets").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let page = s.ok("sam", Method::GET, &format!("/api/v1/works/{heat}/related"), None).await;
    let card = &page["items"][0];
    assert_eq!((card["kind"].as_str(), card["listable"].as_bool()), (Some("movie"), Some(true)), "{card}");
    assert!(card.get("backdrop").is_none(), "a poster card, as Home's rows have");

    // Within the profile's limits; a work it doesn't see has none.
    let alien = s.work("Alien").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'scary')")
        .bind(alien)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.ok("sam", Method::PUT, &limits, Some(json!({ "hidden": ["scary"] }))).await;
    assert_eq!(s.related("kid", heat, "").await, ["Collateral", "Arrival"]);
    let unseen = s.send("kid", Method::GET, &format!("/api/v1/works/{alien}/related"), None).await;
    assert_eq!(unseen.status(), StatusCode::NOT_FOUND);

    for bad in ["?limit=0", "?limit=61", "?limit=x"] {
        let response = s.send("sam", Method::GET, &format!("/api/v1/works/{heat}/related{bad}"), None).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let nobody = s.send("nobody", Method::GET, &format!("/api/v1/works/{heat}/related"), None).await;
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);
    let missing = s.send("sam", Method::GET, &format!("/api/v1/works/{}/related", Uuid::from_u128(9)), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}
